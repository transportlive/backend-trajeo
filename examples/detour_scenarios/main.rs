//! Development only: how well detours are found, on generated cases where the
//! truth is known. The lines, shapes and times are real; the vehicles are not.
//!
//! Usage: detour_scenarios cases <timetable.bin> <day, 2026-12-23> [cases per family]
//!        detour_scenarios load <timetable.bin> <day> <vehicles>
//!        detour_scenarios recordings <timetable.bin> <day> <first, unix time> <folder>
//!        detour_scenarios demo <timetable.bin> <day> <now, unix time> <data/demo/detours>

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod cases;
mod demo;
mod recordings;
mod world;

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use bus_backend::carriers::merge::merge;
use bus_backend::core::time::{Day, parse_iso_date, service_origin};
use bus_backend::modules::detours::detector::Detector;
use bus_backend::modules::detours::model::Fix;
use bus_backend::timetable::{Timetable, days::DayCache, snapshot};
use world::{Random, Run};

/// The cost of one refresh with many vehicles, during half an hour.
fn load(t: &Timetable, day: Day, active: &[u32], vehicles: usize) {
    let mut random = Random(7);
    let noon = service_origin(day) + 12 * 3_600;
    let on_road = |trip: &&u32| {
        let pattern = t.pattern_of(**trip);
        let end = t.arrival(**trip, pattern.stop_count - 1);
        pattern.is_straight == 0 && t.departure(**trip, 0) < 12 * 3_600 && end > 12 * 3_600
    };
    let mut fleet: Vec<Run> = active
        .iter()
        .filter(on_road)
        .map(|&trip| Run::new(t, trip, day, &[], &mut random))
        .collect();
    let real = fleet.len();
    let mut detector = Detector::default();
    let (mut spent, mut worst, mut rounds) = (0.0, 0.0f64, 0);
    for step in 0..90 {
        let now = noon + step * 20;
        let mut fixes: Vec<Fix> =
            fleet.iter_mut().filter_map(|run| run.fix(now, &mut random, 0.0)).collect();
        // More vehicles than the operator has: the same ones, under other days.
        let copies = vehicles.div_ceil(fixes.len().max(1)) as i32;
        let more: Vec<Fix> = (1..copies)
            .flat_map(|n| fixes.iter().map(move |f| Fix { day: f.day - n, ..*f }))
            .collect();
        fixes.extend(more);
        fixes.truncate(vehicles);
        let start = Instant::now();
        detector.observe(t, fixes.into_iter(), now, &|_| false);
        let took = start.elapsed().as_secs_f64() * 1e3;
        spent += took;
        worst = worst.max(took);
        rounds += 1;
    }
    println!(
        "{vehicles} vehicles ({real} real trips at noon): {:.2} ms a refresh, worst {worst:.2} ms, \
         {} kB held, {} detours shown",
        spent / f64::from(rounds),
        detector.bytes() / 1024,
        detector.branches.iter().filter(|b| b.is_shown()).count(),
    );
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [command, file, date, rest @ ..] = args.as_slice() else {
        bail!("usage: detour_scenarios cases|load <timetable.bin> <day> [count]");
    };
    let day = parse_iso_date(date).context("a day like 2026-12-23")?;
    let t = merge(vec![snapshot::load(Path::new(file))?], day)?;
    if let ("recordings", [start, dir]) = (command.as_str(), rest) {
        return recordings::run(&t, Path::new(dir), start.parse()?, 16);
    }
    let count = rest.first().map_or(Ok(40), |n| n.parse::<usize>())?;
    let days = DayCache::default().get(&t, day);
    let active: Vec<u32> =
        (0..t.patterns.len() as u32).flat_map(|p| days.of(p).iter().copied()).collect();
    match command.as_str() {
        "cases" => cases::run(&t, day, &active, count),
        "load" => load(&t, day, &active, count),
        "demo" => {
            let dir = rest.get(1).context("the folder of the detours of the replay")?;
            demo::write(&t, &active, count as i64, Path::new(dir))?;
        }
        _ => bail!("unknown command"),
    }
    Ok(())
}
