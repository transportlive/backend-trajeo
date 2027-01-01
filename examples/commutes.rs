//! Development only: what the commute alerts cost on the real network, on a normal
//! morning and when a strike cancels everything at 07:30.
//!
//! Usage: commutes <network.bin> <empty dir> <number of commutes>

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use bus_backend::app::App;
use bus_backend::carriers::model::RawTripUpdate;
use bus_backend::core::clock::Clock;
use bus_backend::core::config::Config;
use bus_backend::core::database::Database;
use bus_backend::core::time::{Day, service_origin};
use bus_backend::modules::commute_alerts::round::look;
use bus_backend::modules::notifications::push::LogSender;
use bus_backend::timetable::Timetable;
use bus_backend::timetable::snapshot;

/// Thursday 2026-12-24.
const DAY: Day = 20_811;
const CARRIERS: [&str; 3] = ["tec", "delijn", "sncb"];

fn at(hour: i64, minute: i64) -> i64 {
    service_origin(DAY) + hour * 3_600 + minute * 60
}

fn memory(name: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix(name));
    line.and_then(|l| l.trim().trim_end_matches(" kB").trim().parse::<u64>().ok()).unwrap_or(0)
        / 1_000
}

/// The same numbers at each run.
struct Dice(u64);

impl Dice {
    fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % most as u64) as usize
    }
}

/// People who take a direct bus between 07:00 and 09:00, each their own.
fn fill(path: &Path, t: &Timetable, count: usize) -> Result<()> {
    let mut db = rusqlite::Connection::open(path)?;
    let tx = db.transaction()?;
    let mut dice = Dice(20_261_224);
    let mut made = 0;
    while made < count {
        let trip = dice.below(t.trips.len()) as u32;
        let pattern = t.pattern_of(trip);
        let carrier = t.carrier_of(t.route_of(trip));
        if pattern.stop_count < 6 || !CARRIERS.contains(&carrier) || !t.trip_runs_on(trip, DAY) {
            continue;
        }
        let board = dice.below(pattern.stop_count as usize - 4) as u32;
        let minute = t.departure(trip, board) / 60;
        if !(420..540).contains(&minute) {
            continue;
        }
        let stop = |p: u32| t.text(t.stops[t.stop_at(pattern, p) as usize].id);
        let (user, from) = (format!("user-{made}"), minute - dice.below(15) as u32);
        tx.execute(
            "INSERT INTO users (id, email, password, display_name, created_at, terms_version,
               terms_accepted_at, last_active_day) VALUES (?1, ?1, '', '', 0, '', 0, 0)",
            [&user],
        )?;
        tx.execute(
            "INSERT INTO commutes (id, user_id, name, from_stop, to_stop, routes, days, from_minute,
               to_minute, created_at) VALUES (?1, ?1, '', ?2, ?3, '[]', 127, ?4, ?5, 0)",
            rusqlite::params![user, stop(board), stop(board + 4), from, from + 60],
        )?;
        tx.execute(
            "INSERT INTO commute_rules (commute_id, user_id, minutes_before, show_places, language,
               created_at) VALUES (?1, ?1, 30, 0, 'fr', 0)",
            [&user],
        )?;
        made += 1;
    }
    Ok(tx.commit()?)
}

/// Every trip of a carrier until noon.
fn all_cancelled(t: &Timetable, carrier: &str) -> Vec<RawTripUpdate> {
    let is_near = |trip: &u32| {
        let start = t.trips[*trip as usize].start;
        t.carrier_of(t.route_of(*trip)) == carrier
            && (6 * 3_600..12 * 3_600).contains(&i64::from(start))
            && t.trip_runs_on(*trip, DAY)
    };
    let cancelled = |trip: u32| RawTripUpdate {
        trip_id: t.trip_id(trip),
        day: DAY,
        cancelled: true,
        ..RawTripUpdate::default()
    };
    (0..t.trips.len() as u32).filter(is_near).map(cancelled).collect()
}

fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [network, dir, count] = &arguments[..] else { anyhow::bail!("see examples/commutes.rs") };
    let (dir, count) = (Path::new(dir), count.parse::<usize>()?);
    let timetable = Arc::new(snapshot::load(Path::new(network))?);
    let path = dir.join("bus.db");
    let store = Arc::new(Database::open(&path)?);
    fill(&path, &timetable, count)?;
    let data = dir.to_string_lossy().into_owned();
    let config = Config::from_lookup(&|name| (name == "DATA_DIR").then(|| data.clone()))?;
    let clock = Clock::Fixed(at(7, 0));
    let sender = Box::new(LogSender);
    let (app, mut engine) = App::new(config, clock, timetable.clone(), store.clone(), sender)?;
    println!("{count} commutes, memory {} MB", memory("VmRSS:"));

    let mut round = |time: i64, name: &str, cancelled: bool| -> Result<()> {
        for carrier in CARRIERS {
            let list = if cancelled { all_cancelled(&timetable, carrier) } else { Vec::new() };
            engine.set_updates(carrier, time, list);
        }
        app.publish(engine.refresh(time));
        let state = app.state();
        let started = Instant::now();
        let (letters, _, summary) = look(&app, &store, &state, time).context("a round")?;
        println!(
            "{name:32} {:5} near, {:4} searches, {:5} letters, {:6.0} ms, memory {} MB, at most {}",
            summary.near,
            summary.searches,
            letters.len(),
            started.elapsed().as_secs_f64() * 1e3,
            memory("VmRSS:"),
            memory("VmHWM:"),
        );
        let with_next = letters.iter().filter(|l| l.body.contains("suivant :")).count();
        let without = letters.iter().filter(|l| l.body.contains("Aucun")).count();
        if !letters.is_empty() {
            println!("{:32} {with_next} with a departure, {without} with none", "");
        }
        Ok(())
    };
    round(at(3, 0), "03:00", false)?;
    round(at(7, 29), "07:29", false)?;
    round(at(7, 29) + 30, "07:29:30", false)?;
    for step in 0..6 {
        round(at(7, 30) + step * 30, &format!("strike, round {}", step + 1), true)?;
    }
    Ok(())
}
