//! Development only: what each stage of a refresh costs, and what a day of
//! statistics writes on the disk. Used by `scripts/measure.sh`.
//!
//! Usage: costs prepare <network.bin> <carriers dir>
//!        costs refresh <network.bin> <carriers dir>
//!        costs day <network.bin> <empty dir>

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Result, bail};
use bus_backend::carriers::Registry;
use bus_backend::carriers::merge::merge_files;
use bus_backend::carriers::model::{Context, Observation, RawTripUpdate, Realtime};
use bus_backend::core::database::Database;
use bus_backend::core::time::{local_day, service_origin};
use bus_backend::modules::history::recorder::History;
use bus_backend::modules::open_data::PunctualityBook;
use bus_backend::modules::statistics::Stats;
use bus_backend::modules::vehicles::engine::Engine;
use bus_backend::timetable::Timetable;
use bus_backend::timetable::build;
use bus_backend::timetable::days::DayCache;
use bus_backend::timetable::snapshot;

/// 2026-12-24 at 10:03:27 in Brussels, near the end of the recordings.
const NOW: i64 = 1_798_103_007;
const ROUNDS: usize = 21;

fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["prepare", network, carriers] => prepare(Path::new(network), Path::new(carriers)),
        ["refresh", network, carriers] => refresh(Path::new(network), Path::new(carriers)),
        ["day", network, dir] => day(Path::new(network), Path::new(dir)),
        _ => bail!("usage: see examples/costs.rs"),
    }
}

/// Most memory in use since the last call, in MB.
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let peak = line.and_then(|l| l.trim().trim_end_matches(" kB").parse::<u64>().ok());
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    peak.unwrap_or(0) * 1_024 / 1_000_000
}

/// Builds the timetables, with the time and the size of each.
fn prepare(network: &Path, carriers: &Path) -> Result<()> {
    let registry = Registry::enabled(&[])?;
    let mut parts = Vec::new();
    let show = |name: &str, started: Instant, path: &Path| {
        let size = path.metadata().map_or(0, |m| m.len()) as f64 / 1e6;
        let (took, peak) = (started.elapsed().as_secs_f64(), peak());
        println!("{name:34} {took:8.2} s, file {size:5.1} MB, memory {peak:4} MB at most");
    };
    for carrier in registry.iter() {
        let id = carrier.profile().id;
        let (zip, output) = (carriers.join(id).join("gtfs.zip"), network.with_file_name(id));
        let started = Instant::now();
        let folder = output.parent();
        let (mut timetable, _) =
            build::build(&mut build::ZipSource::new(&zip)?, &carrier.import(), folder)?;
        snapshot::save(&mut timetable, &output)?;
        show(&format!("build {id}"), started, &output);
        parts.push(output);
    }
    let started = Instant::now();
    merge_files(&parts.iter().map(|p| p.as_path()).collect::<Vec<_>>(), network, local_day(NOW))?;
    show("merge", started, network);
    Ok(())
}

/// Runs a stage many times and prints the median, in milliseconds.
fn time<T>(name: &str, mut stage: impl FnMut() -> T) -> T {
    let mut times = Vec::new();
    let mut last = None;
    for _ in 0..ROUNDS {
        let started = Instant::now();
        let result = stage();
        times.push(started.elapsed().as_secs_f64() * 1e3);
        last = Some(result);
    }
    times.sort_by(f64::total_cmp);
    println!("{name:34} {:8.2} ms", times[times.len() / 2]);
    last.unwrap()
}

fn refresh(network: &Path, carriers: &Path) -> Result<()> {
    let registry = Registry::enabled(&[])?;
    let started = Instant::now();
    let timetable = Arc::new(snapshot::load(network)?);
    println!("{:34} {:8.2} ms", "load the timetable", started.elapsed().as_secs_f64() * 1e3);
    let days = DayCache::default();
    let mut engine = Engine::new(timetable.clone(), Arc::default(), &registry);
    let book = PunctualityBook::default();
    for carrier in registry.iter() {
        let id = carrier.profile().id;
        for spec in carrier.feeds() {
            let path = carriers.join(id).join("replay").join(format!("{}-00.json", spec.samples));
            let Ok(bytes) = std::fs::read(&path) else { continue };
            let mut decoder = carrier.decoder();
            let context = Context { timetable: &timetable, days: &days, now: NOW };
            let name = format!("decode {id} {}, {} KB", spec.kind.name(), bytes.len() / 1_000);
            let feed = time(&name, || decoder.decode(spec.kind, &bytes, &context).unwrap());
            if let Realtime::TripUpdates(updates) = &feed {
                book.observe(id, &timetable, &[], NOW);
                time(&format!("count the passages of {id}"), || {
                    book.observe(id, &timetable, &updates.items, NOW);
                });
            }
            let started = Instant::now();
            engine.apply(id, feed);
            let took = started.elapsed().as_secs_f64() * 1e3;
            println!("{:34} {took:8.2} ms", format!("apply {id} {}", spec.kind.name()));
        }
    }
    let mut now = NOW;
    let state = time("refresh, frames included", || {
        now += 1;
        engine.refresh(now)
    });
    println!("{:34} {:8}", "vehicles", state.vehicles.len());
    let dir = std::env::temp_dir().join(format!("costs-{}", std::process::id()));
    time("history of a refresh", || {
        let _ = std::fs::remove_dir_all(&dir);
        History::open(&dir, i64::MAX).unwrap().record(&state).unwrap();
    });
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// What the process sent to the disk.
fn written() -> u64 {
    let text = std::fs::read_to_string("/proc/self/io").unwrap_or_default();
    let line = text.lines().find_map(|line| line.strip_prefix("write_bytes: "));
    line.and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// Trip updates as the operators send them: each running trip with the stops it
/// passed, as if every one were a little late.
fn updates(t: &Timetable, trips: &[u32], day: i32, now: i64) -> Vec<RawTripUpdate> {
    let clock = now - service_origin(day);
    let running = trips.iter().filter(|&&trip| {
        let last = t.pattern_of(trip).stop_count - 1;
        i64::from(t.departure(trip, 0)) <= clock && clock < i64::from(t.arrival(trip, last)) + 900
    });
    let update = |&trip: &u32| {
        let pattern = t.pattern_of(trip);
        let delay = (trip % 400) as i32 - 60;
        let seen = (0..pattern.stop_count).map(|position| Observation {
            sequence: u32::from(t.pattern_sequences[(pattern.first_stop + position) as usize]),
            delay,
            time: service_origin(day) + i64::from(t.departure(trip, position)) + i64::from(delay),
        });
        let observations = seen.filter(|o| o.time <= now).collect();
        RawTripUpdate { trip_id: t.trip_id(trip), day, observations, ..<_>::default() }
    };
    running.map(update).collect()
}

/// A day of the service without its feeds: every trip of the carriers that
/// publish delays, the maintenance every ten minutes.
fn day(network: &Path, dir: &Path) -> Result<()> {
    let registry = Registry::enabled(&[])?;
    let t = snapshot::load(network)?;
    let day = local_day(NOW) - 1;
    let start = service_origin(day);
    peak();
    let mut trips: HashMap<&'static str, Vec<u32>> = HashMap::new();
    for trip in (0..t.trips.len() as u32).filter(|&trip| t.trip_runs_on(trip, day)) {
        let owner = registry.owner(t.text(t.route_of(trip).id)).unwrap().profile();
        if owner.capabilities.delays {
            trips.entry(owner.id).or_default().push(trip);
        }
    }
    let database = Database::open(&dir.join("bus.db"))?;
    let stats = Stats::open(&dir.join("stats"), start)?;
    let book = PunctualityBook::default();
    let (mut passages, mut spent) = (0, [0.0; 2]);
    let mut bytes = [0; 2];
    for now in (start..start + 27 * 3_600).step_by(60) {
        for (id, trips) in &trips {
            let measures = book.observe(id, &t, &updates(&t, trips, day, now), now);
            passages += measures.len();
            stats.observe(now, measures);
        }
        let (before, started) = (written(), Instant::now());
        stats.tick(now, true)?;
        let is_maintenance = now % 600 == 0;
        if is_maintenance {
            stats.flush()?;
        }
        bytes[0] += written() - before;
        spent[0] += started.elapsed().as_secs_f64();
        if is_maintenance {
            let (before, started) = (written(), Instant::now());
            book.flush(&database)?;
            anyhow::ensure!(database.compact()?);
            bytes[1] += written() - before;
            spent[1] += started.elapsed().as_secs_f64();
        }
    }
    println!("{passages} passages in a day, memory {} MB at most", peak());
    for (name, at) in [("statistics", 0), ("punctuality, in the database", 1)] {
        println!("{name:30} {:8.1} MB written, {:6.1} s", bytes[at] as f64 / 1e6, spent[at]);
    }
    Ok(())
}
