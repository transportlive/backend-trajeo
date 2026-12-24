//! Made-up detours for a server in replay mode. The recordings last four minutes:
//! too short for three vehicles to do the same thing. The answers of the API say
//! `demo: true`, and a server that is not in replay mode does not read them.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use bus_backend::core::geo::{Point5, Track, slice_shape};
use bus_backend::modules::detours::detector::branch::Branch;
use bus_backend::modules::detours::detector::geometry::{gap, locate};
use bus_backend::modules::detours::model::{LineKey, State};
use bus_backend::modules::detours::repository::Files;
use bus_backend::timetable::Timetable;

use crate::world::{Random, around, road_of};

type Road = Vec<(Point5, u16)>;

/// Town, state, vehicles, minutes since the first one, both directions.
const PLACES: [(f64, f64, State, u32, i64, bool); 5] = [
    (50.4669, 4.8675, State::Active, 5, 85, true),
    (50.6337, 5.5675, State::Ending, 7, 190, true),
    (50.4108, 4.4446, State::Active, 3, 30, false),
    (50.4542, 3.9523, State::Unknown, 4, 600, true),
    (50.5891, 5.8624, State::Over, 6, 240, false),
];

/// Every line that drives this road in this direction, with one of its shapes.
fn lines_on(t: &Timetable, road: &Road) -> BTreeMap<LineKey, (String, u32)> {
    let mut found = BTreeMap::new();
    for pattern in t.patterns.iter().filter(|p| p.is_straight == 0) {
        let line = LineKey {
            route_id: t.text(t.routes[pattern.route as usize].id).to_owned(),
            direction: pattern.direction,
        };
        if found.contains_key(&line) {
            continue;
        }
        if locate(road, &Track::new(&t.shape(pattern.shape)), 25.0).is_some() {
            let trip = &t.trips[pattern.first_trip as usize];
            found.insert(line, (t.text(trip.headsign).to_owned(), pattern.shape));
        }
    }
    found
}

fn branch(t: &Timetable, road: &Road, way: Vec<Point5>, detour: u64) -> Option<Branch> {
    let lines = lines_on(t, road);
    let (_, shape) = lines.values().next()?;
    let shape = t.shape(*shape);
    let track = Track::new(&shape);
    let (from, to) = locate(road, &track, 25.0)?;
    let start = (from - 1_000.0).max(0.0);
    let reference = slice_shape(&shape, start, (to + 1_000.0).min(track.length()));
    let (exit, back) = (from - start, to - start);
    let mut branch = Branch::restored(reference, (exit, exit), (back, back));
    branch.detour = detour;
    branch.is_demo = true;
    branch.is_known = true;
    branch.path = way;
    branch.lines = lines.into_iter().map(|(line, (headsign, _))| (line, headsign)).collect();
    Some(branch)
}

pub fn write(t: &Timetable, active: &[u32], now: i64, dir: &Path) -> Result<()> {
    let mut random = Random(11);
    let mut branches = Vec::new();
    for (i, (lat, lon, state, vehicles, minutes, both)) in PLACES.into_iter().enumerate() {
        let center = Point5::from_degrees(lat, lon);
        let draw = |random: &mut Random| {
            let trip = active[random.below(active.len())];
            let road = road_of(t, trip, random)?;
            let is_near = (500.0..3_500.0).contains(&gap(road[road.len() / 2].0, center));
            let is_short = road.len() < 24;
            (is_near && is_short).then_some(road)
        };
        let road = (0..200_000).find_map(|_| draw(&mut random)).context("no road there")?;
        let way = around(&road, &mut random);
        let reversed: Road = road.iter().rev().map(|(p, h)| (*p, (h + 180) % 360)).collect();
        let back_way = way.iter().rev().copied().collect();
        let mut group: Vec<Branch> = branch(t, &road, way, i as u64 + 1).into_iter().collect();
        if both {
            group.extend(branch(t, &reversed, back_way, i as u64 + 1));
        }
        for (n, branch) in group.iter_mut().enumerate() {
            branch.state = state;
            branch.first = now - minutes * 60;
            branch.last = now - if state == State::Unknown { 9 * 3_600 } else { 400 };
            branch.ended = (state == State::Over).then_some(now - 900);
            // Shared between both directions.
            branch.trips = if n == 1 { vehicles / 2 } else { vehicles };
        }
        if let [first, _] = group.as_mut_slice() {
            first.trips = vehicles - vehicles / 2;
        }
        for b in &group {
            println!("{state:?}: {:?}", b.lines);
        }
        branches.extend(group);
    }
    Files::open(dir)?.save_current(branches.iter())?;
    Ok(())
}
