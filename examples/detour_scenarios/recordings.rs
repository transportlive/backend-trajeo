//! What the detector says of recorded answers of the operator: every place where
//! one vehicle was away from its line, and the detours that would be shown.

use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result};
use bus_backend::carriers::Registry;
use bus_backend::carriers::model::{Context, FeedKind, Realtime};
use bus_backend::core::geo::encode_polyline;
use bus_backend::modules::detours::detector::Detector;
use bus_backend::modules::detours::model::Fix;
use bus_backend::timetable::{Timetable, days::DayCache};

/// `dir` holds `vehicles-00.json` and the next ones, some seconds apart.
pub fn run(t: &Timetable, dir: &Path, start: i64, step: i64) -> Result<()> {
    let registry = Registry::enabled(&[])?;
    let carrier = registry.get("tec").context("this carrier gives positions")?;
    let mut decoder = carrier.decoder();
    let days = DayCache::default();
    let mut files: Vec<_> = fs::read_dir(dir)?.filter_map(|e| Some(e.ok()?.path())).collect();
    files.retain(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("vehicles-")));
    files.sort();
    let mut detector = Detector::default();
    let mut positions = 0;
    for (i, file) in files.iter().enumerate() {
        let now = start + step * i as i64;
        let context = Context { timetable: t, days: &days, now };
        let answer = decoder.decode(FeedKind::Positions, &fs::read(file)?, &context)?;
        let Realtime::Positions(answer) = answer else { continue };
        let fixes: Vec<Fix> = answer
            .items
            .iter()
            .filter_map(|v| {
                Some(Fix {
                    trip: t.find_trip(&v.trip_id)?,
                    day: v.day,
                    point: v.point,
                    time: v.time,
                    bearing: v.bearing,
                    speed_kmh: v.speed_kmh,
                })
            })
            .collect();
        positions += fixes.len();
        // Everything counts as announced: no doubt helps to hide a false alarm.
        detector.observe(t, fixes.into_iter(), now, &|_| true);
    }
    let shown = detector.branches.iter().filter(|b| b.is_shown()).count();
    println!(
        "{} answers, {positions} positions: {} places left and joined again, {shown} detours shown",
        files.len(),
        detector.branches.len()
    );
    for branch in &detector.branches {
        let (from, to) = branch.section();
        println!(
            "{:?} {} trips, {:.0} m left out, {} points, driven {}, left out {}",
            branch.lines.iter().map(|(l, sign)| (&l.route_id, sign)).collect::<Vec<_>>(),
            branch.trips,
            to - from,
            branch.path.len(),
            encode_polyline(&branch.path),
            encode_polyline(&branch.skipped())
        );
    }
    Ok(())
}
