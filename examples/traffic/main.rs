//! Development only: how well the state of the road is found, and what it costs.
//!
//! Usage: traffic recording <network.bin> <carriers folder>
//!        traffic simulate <network.bin> <folder> <part of the timetable>
//!        traffic load <network.bin> <part of the timetable> <days at once>
//!        traffic coverage <network.bin> <part of the timetable>
//!
//! `coverage` counts the streets with enough planned buses in some town centres.
//! `simulate` runs made-up buses on the real lines, on a road whose state is known.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod city;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use bus_backend::carriers::Registry;
use bus_backend::carriers::model::{Context, FeedKind};
use bus_backend::core::config::TrafficMode;
use bus_backend::core::geo::Point5;
use bus_backend::core::time::{Day, iso_weekday, service_origin};
use bus_backend::modules::reports::crowding::Board;
use bus_backend::modules::traffic::model::{Pass, Reference, State, Verdict};
use bus_backend::modules::traffic::sections::Sections;
use bus_backend::modules::traffic::{Traffic, frequency, service};
use bus_backend::modules::vehicles::engine::Engine;
use bus_backend::timetable::{Timetable, snapshot};
use city::{City, Habits, Random, Road};

const HOUR: i64 = 3_600;

fn at(values: &mut [f64], share: f64) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    let index = (values.len().saturating_sub(1)) as f64 * share;
    values.get(index as usize).copied().unwrap_or(f64::NAN)
}

fn spread(name: &str, mut values: Vec<f64>) {
    let shares = [0.1, 0.25, 0.5, 0.75, 0.9];
    let found: Vec<String> = shares.iter().map(|s| format!("{:.2}", at(&mut values, *s))).collect();
    println!("{name}: n {} p10/25/50/75/90 {}", values.len(), found.join(" "));
}

/// How two trips on one section differ: the noise of one measure.
fn noise(passes: &[Pass]) {
    let mut by: HashMap<u32, Vec<&Pass>> = HashMap::new();
    passes.iter().for_each(|p| by.entry(p.section).or_default().push(p));
    let pairs = by.values().flat_map(|v| v.windows(2));
    spread(
        "|ln| of two trips",
        pairs.map(|w| f64::from(w[0].pace / w[1].pace).ln().abs()).collect(),
    );
    let ratios: Vec<f64> = passes.iter().map(|p| f64::from(p.pace / p.planned)).collect();
    spread("measured / planned", ratios);
    spread("km/h", passes.iter().map(|p| 3.6 / f64::from(p.pace)).collect());
}

fn recording(t: &Arc<Timetable>, folder: &Path) -> Result<()> {
    let registry = Registry::enabled(&[])?;
    let mut engine = Engine::new(t.clone(), Arc::new(Board::default()), &registry);
    let days = engine.days();
    let traffic = Traffic::open(TrafficMode::On, None)?;
    for carrier in registry.iter().filter(|c| c.profile().capabilities.delays) {
        let id = carrier.profile().id;
        let mut decoder = carrier.decoder();
        let mut feed = |kind, name: String| {
            let bytes = std::fs::read(folder.join(id).join("replay").join(name))?;
            decoder.decode(kind, &bytes, &Context { timetable: t, days: &days, now: 0 })
        };
        let Ok(updates) = feed(FeedKind::TripUpdates, "trip-updates-00.json".into()) else {
            continue;
        };
        engine.apply(id, updates);
        for round in 0..100 {
            let Ok(positions) = feed(FeedKind::Positions, format!("vehicles-{round:02}.json"))
            else {
                break;
            };
            let now = positions.feed_time();
            engine.apply(id, positions);
            let state = engine.refresh(now);
            let started = Instant::now();
            service::observe(&traffic, &state, now);
            println!("round {round}: {} vehicles, {:?}", state.vehicles.len(), started.elapsed());
        }
    }
    let passes = traffic.passes();
    let mut trips: HashMap<u32, usize> = HashMap::new();
    passes.iter().for_each(|p| *trips.entry(p.section).or_default() += 1);
    let most = trips.values().filter(|n| **n >= 3).count();
    println!("{} passages, {} sections, {most} with 3 trips", passes.len(), trips.len());
    noise(&passes);
    println!("{:?}\n{:?}", traffic.size(), traffic.published().verdicts);
    Ok(())
}

/// A working day of a school week, seven days after the start of the timetable.
fn workday(t: &Timetable) -> Day {
    let days = frequency::typical_days(t);
    days.into_iter().find(|d| iso_weekday(*d) == 2).unwrap_or(t.base_day)
}

/// The normal speed of each section, around the one of the timetable.
fn road(t: &Timetable, wanted: &[bool], error: f64) -> Road {
    let sections = Sections::build(t, wanted);
    let mut random = Random(7);
    let mut planned = vec![(0.0, 0.0); sections.list.len()];
    for pattern in t.patterns.iter().filter(|p| p.trip_count > 0) {
        let last = pattern.stop_count - 1;
        let trip = pattern.first_trip;
        let seconds = t.arrival(trip, last) - t.departure(trip, 0);
        let pace = f64::from(seconds) / (t.along(pattern, last) - t.along(pattern, 0)).max(1.0);
        for span in sections.along(pattern.shape) {
            let slot = &mut planned[span.section as usize];
            *slot = (
                slot.0 + pace * f64::from(pattern.trip_count),
                slot.1 + f64::from(pattern.trip_count),
            );
        }
    }
    let pace = planned.iter().map(|(sum, count)| {
        let pace: f64 = if *count > 0.0 { sum / count } else { 0.1 };
        (pace * 0.65 * (random.normal() * error).exp()).clamp(0.045, 0.5)
    });
    Road { pace: pace.collect(), sections, events: Vec::new() }
}

fn truth(factor: f64) -> State {
    match factor {
        f if f < 1.6 => State::Free,
        f if f < 2.6 => State::Slow,
        _ => State::Jammed,
    }
}

struct Score {
    /// Truth, then what was said; minutes of sections.
    table: [[u32; 3]; 3],
    /// Seconds before an event is said, and before its end is.
    found: Vec<f64>,
    ended: Vec<f64>,
    missed: usize,
    timetable: u32,
    /// Sections and metres with a state at 08:00.
    known: (usize, u64),
}

/// Runs a morning and compares, every minute, what is said with the truth.
/// The minutes just after a change are apart: they make the delay.
fn morning(
    t: &Arc<Timetable>,
    wanted: &[bool],
    road: &Road,
    traffic: &Traffic,
    mut city: City,
    from: i64,
    to: i64,
) -> Score {
    let mut score = Score {
        table: [[0; 3]; 3],
        found: vec![],
        ended: vec![],
        missed: 0,
        timetable: 0,
        known: (0, 0),
    };
    let mut said: HashMap<u32, Vec<(i64, State)>> = HashMap::new();
    let mut readings = Vec::new();
    for now in from..to {
        city.step(road, now, |reading| readings.push(reading));
        if now % 20 != 0 {
            continue;
        }
        traffic.observe(t, wanted, readings.drain(..), now);
        let published = traffic.published();
        if published.time != now || now < from + 1_800 {
            continue;
        }
        if now % 86_400 / HOUR == 7 && now % HOUR < 60 {
            // 08:00 in winter time.
            let length = |v: &Verdict| u64::from(road.sections.list[v.section as usize].length);
            score.known = (published.verdicts.len(), published.verdicts.iter().map(length).sum());
        }
        for v in &published.verdicts {
            said.entry(v.section).or_default().push((now, v.state));
            score.timetable += u32::from(v.reference == Reference::Timetable);
            let is_settled = road.events.iter().filter(|e| e.0 == v.section);
            let is_settled =
                is_settled.flat_map(|e| [e.2, e.3]).all(|c| !(c..c + 1_200).contains(&now));
            if is_settled {
                let truth = truth(road.factor(v.section, now));
                score.table[truth as usize][v.state as usize] += 1;
            }
        }
    }
    for (section, _, start, end) in &road.events {
        let Some(said) = said.get(section) else { continue };
        // Only where the state was known before: elsewhere nothing could be seen.
        if !said.iter().any(|(time, _)| (start - 600..*start).contains(time)) {
            continue;
        }
        let first =
            said.iter().find(|(time, state)| (start..end).contains(&time) && *state != State::Free);
        match first {
            Some((time, _)) => score.found.push((time - start) as f64 / 60.0),
            None => score.missed += 1,
        }
        if first.is_some() {
            let free = said.iter().find(|(time, state)| time >= end && *state == State::Free);
            score.ended.extend(free.map(|(time, _)| (time - end) as f64 / 60.0));
        }
    }
    score
}

fn tell(name: &str, score: Score) {
    println!("== {name}");
    for (truth, row) in ["free", "slow", "jammed"].iter().zip(score.table) {
        let all = row.iter().sum::<u32>();
        if all == 0 {
            continue;
        }
        let shares = row.map(|n| format!("{:.1} %", f64::from(n) * 100.0 / f64::from(all)));
        println!(
            "  really {truth}: said free {}, slow {}, jammed {} ({all})",
            shares[0], shares[1], shares[2]
        );
    }
    println!("  compared with the timetable: {}", score.timetable);
    println!("  08:00: {} sections, {} km", score.known.0, score.known.1 / 1_000);
    if !score.found.is_empty() {
        println!("  events never said: {} of {}", score.missed, score.missed + score.found.len());
        spread("  minutes to say it", score.found);
        spread("  minutes to say it is over", score.ended);
    }
}

fn simulate(t: &Arc<Timetable>, folder: &Path, part: &str) -> Result<()> {
    let wanted: Vec<bool> = t.parts.iter().map(|p| t.text(p.id) == part).collect();
    let mut road = road(t, &wanted, 0.3);
    let monday = workday(t) - 1;
    let morning_of =
        |day: Day| (service_origin(day) + 6 * HOUR + 1_800, service_origin(day) + 9 * HOUR);
    let traffic = Traffic::open(TrafficMode::On, Some(folder))?;

    // The first day: only the timetable to compare with.
    let (from, to) = morning_of(monday);
    let run = |road: &Road, traffic: &Traffic, day, habits, from, to| {
        let city = City::new(t, &wanted, &[day], from, to).with(habits);
        morning(t, &wanted, road, traffic, city, from, to)
    };
    let usual = Habits { breaks: 0.05, breakdowns: 0.0 };
    tell("first day, free road", run(&road, &traffic, monday, usual, from, to));
    noise(&traffic.passes());
    println!("  streets with a bus: {} km", road.sections.network_meters(None) / 1_000);
    for day in 1..5 {
        let (from, to) = morning_of(monday + day);
        run(&road, &traffic, monday + day, usual, from, to);
    }
    println!("after 5 days: {:?}", traffic.size());
    let started = Instant::now();
    traffic.save()?;
    println!(
        "saved in {:?}: {} bytes",
        started.elapsed(),
        std::fs::metadata(folder.join("references.bin"))?.len()
    );

    let (from, to) = morning_of(monday + 7);
    tell("free road", run(&road, &traffic, monday + 7, usual, from, to));
    let odd = Habits { breaks: 0.3, breakdowns: 0.05 };
    let (from, to) = morning_of(monday + 8);
    tell("free road, breaks and breakdowns", run(&road, &traffic, monday + 8, odd, from, to));
    for (day, factor) in [(9, 2.0), (10, 3.0), (11, 5.0)] {
        let mut random = Random(11);
        let (from, to) = morning_of(monday + day);
        let middle = service_origin(monday + day) + 7 * HOUR + 1_800;
        road.events.clear();
        for section in 0..road.sections.list.len() as u32 {
            if random.unit() < 0.1 {
                road.events.push((section, factor, middle, middle + 2_700));
            }
        }
        let name = format!("{factor} times slower on 10 % of the sections, 07:30 to 08:15");
        tell(&name, run(&road, &traffic, monday + day, usual, from, to));
    }
    Ok(())
}

fn load(t: &Arc<Timetable>, part: &str, days: usize) -> Result<()> {
    let wanted: Vec<bool> = t.parts.iter().map(|p| t.text(p.id) == part).collect();
    let road = road(t, &wanted, 0.3);
    let first = workday(t);
    let days: Vec<Day> =
        (0..days as i32).map(|i| first + [0, 1, 2, 3, 7, 8, 9, 10][i as usize % 8]).collect();
    let from = service_origin(first) + 6 * HOUR + 1_800;
    let to = from + 90 * 60;
    let mut city = City::new(t, &wanted, &days, from, to);
    let traffic = Traffic::open(TrafficMode::On, None)?;
    let (mut readings, mut spent, mut worst, mut count) =
        (Vec::new(), Duration::ZERO, Duration::ZERO, 0u32);
    for now in from..to {
        city.step(&road, now, |reading| readings.push(reading));
        if now % 20 != 0 {
            continue;
        }
        let started = Instant::now();
        traffic.observe(t, &wanted, readings.drain(..), now);
        let last = started.elapsed();
        if now >= to - 1_800 {
            (spent, worst, count) = (spent + last, worst.max(last), count + 1);
        }
    }
    println!(
        "{} vehicles: {:?} for a refresh, {worst:?} at most",
        city.running(),
        spent / count.max(1)
    );
    println!("{:?}", traffic.size());
    let started = Instant::now();
    let all = bus_backend::core::geo::BBox([2.0, 49.0, 7.0, 52.0]);
    let view = service::view(&traffic.published(), &all, 80.0, false);
    let json = serde_json::to_vec(&view)?;
    let packed = bus_backend::core::files::compress(&json, 3)?;
    println!(
        "whole country: {} sections, {} bytes, {} packed, {:?}",
        view.items.len(),
        json.len(),
        packed.len(),
        started.elapsed()
    );
    Ok(())
}

/// Town centres, on the grid of `Sections::network_meters`.
const TOWNS: [(&str, [f64; 4]); 5] = [
    ("Namur", [4.84, 50.44, 4.90, 50.48]),
    ("Liège", [5.54, 50.60, 5.62, 50.66]),
    ("Charleroi", [4.40, 50.38, 4.48, 50.44]),
    ("Mons", [3.92, 50.44, 3.98, 50.48]),
    ("Arlon", [5.78, 49.66, 5.84, 49.70]),
];

fn coverage(t: &Arc<Timetable>, part: &str) {
    let wanted: Vec<bool> = t.parts.iter().map(|p| t.text(p.id) == part).collect();
    let sections = Sections::build(t, &wanted);
    let by_shape: HashMap<_, _> =
        t.patterns.iter().map(|p| (p.shape, sections.along(p.shape).to_vec())).collect();
    let day = workday(t);
    let counts = frequency::passes(t, &wanted, &by_shape, sections.list.len(), day);
    let counts = counts.as_chunks::<{ frequency::SLOTS }>().0;
    for (name, corners) in TOWNS {
        let area = bus_backend::core::geo::BBox(corners);
        let served = sections.network_meters(Some(&area));
        print!("{name}: {} km;", served / 1_000);
        for slot in [46, 60, 98, 126] {
            let near = |place: &Point5| {
                area.contains(f64::from(place.lat) / 1e5, f64::from(place.lon) / 1e5)
            };
            let busy = sections.list.iter().zip(counts).filter(|(section, slots)| {
                near(&section.middle) && slots[slot].saturating_add(slots[slot + 1]) >= 3
            });
            let meters: u64 = busy.map(|(section, _)| u64::from(section.length)).sum();
            print!(" {:02}:{}0 {} %", slot / 6, slot % 6, 100 * meters / served.max(1));
        }
        println!();
    }
}

fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let open = |path: &str| snapshot::load(Path::new(path)).map(Arc::new).context("no timetable");
    match arguments[..] {
        ["recording", network, folder] => recording(&open(network)?, Path::new(folder)),
        ["simulate", network, folder, part] => simulate(&open(network)?, Path::new(folder), part),
        ["load", network, part, days] => load(&open(network)?, part, days.parse()?),
        ["coverage", network, part] => {
            coverage(&open(network)?, part);
            Ok(())
        }
        _ => bail!("see the top of examples/traffic/main.rs"),
    }
}
