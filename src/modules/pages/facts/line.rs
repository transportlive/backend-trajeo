//! A line: its stops in each direction, and when it runs.

use std::collections::BTreeMap;

use super::{Sign, Source, Week, add, app_path, sign};
use crate::carriers::model::Profile;
use crate::core::time::Day;
use crate::modules::pages::book::{Line, Reference};
use crate::modules::pages::model::Link;
use crate::modules::pages::paths::{Kind, with_key};
use crate::timetable::Timetable;
use crate::timetable::model::NONE;
use crate::timetable::naming::hash64;

pub struct Direction {
    pub headsign: String,
    /// Names of the stops, with their page when they have one.
    pub stops: Vec<(String, Option<Link>)>,
    /// Departures from the first stop of each trip.
    pub week: Week,
}

pub struct LineFacts {
    pub sign: Sign,
    pub long_name: String,
    /// Tells apart the lines of one carrier with the same number.
    pub area: Option<&'static str>,
    pub carrier: &'static Profile,
    /// End of its address.
    pub tail: String,
    pub app_path: String,
    pub directions: Vec<Direction>,
    pub dataset: Day,
}

/// Departures of each direction, with the pattern that has most trips.
type Ways = BTreeMap<u32, (u32, Week)>;

pub fn ways(t: &Timetable, reference: &Reference, patterns: &[u32]) -> Ways {
    let mut found = Ways::new();
    for &index in patterns {
        let pattern = &t.patterns[index as usize];
        let way = found.entry(pattern.direction).or_insert((index, Week::default()));
        let rank = |p: u32| (t.patterns[p as usize].trip_count, t.patterns[p as usize].stop_count);
        if rank(index) > rank(way.0) {
            way.0 = index;
        }
        for (at, day) in reference.iter().enumerate() {
            let Some((_, trips)) = day else { continue };
            for &trip in trips.of(index) {
                add(&mut way.1[at], t.departure(trip, 0));
            }
        }
    }
    found.retain(|_, (_, week)| week.iter().any(Option::is_some));
    found
}

/// Indexes of the patterns of some routes.
pub fn patterns(t: &Timetable, routes: &[u32]) -> Vec<u32> {
    (0u32..).zip(&t.patterns).filter(|(_, p)| routes.contains(&p.route)).map(|(i, _)| i).collect()
}

/// The station of a platform, or the stop itself.
pub fn station(t: &Timetable, stop: u32) -> u32 {
    let parent = t.stops[stop as usize].parent;
    if parent == NONE { stop } else { parent }
}

pub fn hash(t: &Timetable, route: u32, ways: &Ways) -> u64 {
    let mut said = t.text(t.routes[route as usize].long_name).to_owned();
    for (pattern, week) in ways.values() {
        for &stop in &t.pattern_stops[t.patterns[*pattern as usize].stops()] {
            said += "\n";
            said += t.text(t.stops[stop as usize].name);
        }
        for hours in week.iter().flatten() {
            said += &format!("\t{} {}", hours.first, hours.last);
        }
    }
    hash64(said.as_bytes())
}

pub fn read(source: &Source, line: &Line) -> Option<LineFacts> {
    let t = source.timetable();
    let main = line.routes[0];
    let route = &t.routes[main as usize];
    let direction = |(pattern, week): (u32, Week)| {
        let pattern = &t.patterns[pattern as usize];
        let mut stations: Vec<u32> =
            t.pattern_stops[pattern.stops()].iter().map(|&s| station(t, s)).collect();
        stations.dedup();
        let name = |s: u32| t.text(t.stops[s as usize].name).to_owned();
        Direction {
            headsign: t.text(t.trips[pattern.first_trip as usize].headsign).to_owned(),
            stops: stations.into_iter().map(|s| (name(s), source.place_link(s))).collect(),
            week,
        }
    };
    let ways = ways(t, &source.book.reference, &patterns(t, &line.routes));
    Some(LineFacts {
        sign: sign(source, main),
        long_name: super::long_name(source, main),
        area: source.app.carriers.area(t, main),
        carrier: source.profile(route.part)?,
        tail: with_key(&super::line_slug(source, main), line.key),
        app_path: app_path(Kind::Line, t.text(route.id)),
        directions: ways.into_values().map(direction).collect(),
        dataset: t.parts[route.part as usize].dataset_day,
    })
}
