//! Chooses the pages: which stops and lines have one, and which of them are
//! worth a place in a search engine.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::book::{Book, Line, Place, Reference};
use super::changes::Changes;
use super::facts::{count, line, place, total};
use super::paths::{Kind, key};
use crate::carriers::selection::vehicle_kind;
use crate::core::time::{Day, iso_weekday};
use crate::modules::vehicles::model::LiveState;
use crate::timetable::Timetable;
use crate::timetable::model::{METRO, NONE, TRAIN};

/// A name without a number that this many routes share is a kind of service
/// (`IC`, `P`), not a line. For a train, always.
const CATEGORY: usize = 5;
/// A line is worth a page from this many trips on a working day: two an hour in
/// the peaks, both ways together. School and seasonal services have fewer. Once
/// chosen it stays, or the school holidays would take it away and bring it back.
const LINE_TRIPS: u32 = 10;
/// A stop with fewer lines is worth a page only where many vehicles call.
const STOP_LINES: usize = 3;
const STOP_DEPARTURES: u32 = 120;

/// The working day with most trips, the Saturday and the Sunday among the next
/// seven days: a public holiday must not stand for the week.
fn reference(state: &LiveState, today: Day) -> Reference {
    let t = &state.timetable;
    let days = |wanted: std::ops::RangeInclusive<u8>| {
        let days = (today..today + 7).filter(|d| wanted.contains(&iso_weekday(*d)));
        let trips = days.map(|day| (day, state.days.get(t, day)));
        // The first of the best ones.
        let best = trips.max_by_key(|(day, trips)| (trips.len(), std::cmp::Reverse(*day)));
        best.filter(|(_, trips)| !trips.is_empty())
    };
    [days(1..=5), days(6..=6), days(7..=7)]
}

/// The id without the version at its end: `H2133` for `H2133-24291`.
fn stem(id: &str) -> &str {
    let split = id.rsplit_once('-');
    let is_version = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
    split.filter(|(stem, version)| !stem.is_empty() && is_version(version)).map_or(id, |s| s.0)
}

/// Stations of each route, sorted.
fn stations(t: &Timetable) -> Vec<Vec<u32>> {
    let mut all = vec![Vec::new(); t.routes.len()];
    for pattern in &t.patterns {
        let stops = t.pattern_stops[pattern.stops()].iter().map(|&s| line::station(t, s));
        all[pattern.route as usize].extend(stops);
    }
    for list in &mut all {
        list.sort_unstable();
        list.dedup();
    }
    all
}

/// The routes with the same number that have half of their stops in common are
/// one line. The first of each group has most trips.
fn groups(t: &Timetable) -> Vec<(Vec<u32>, bool)> {
    let stations = stations(t);
    let mut trips = vec![0u32; t.routes.len()];
    t.patterns.iter().for_each(|p| trips[p.route as usize] += p.trip_count);
    let mut same: BTreeMap<(u32, u32, &str), Vec<u32>> = BTreeMap::new();
    for (index, route) in (0u32..).zip(&t.routes) {
        same.entry((route.part, route.kind, t.text(route.short_name))).or_default().push(index);
    }
    let mut found: Vec<(Vec<u32>, bool)> = Vec::new();
    for ((_, kind, number), mut routes) in same {
        let has_digit = number.bytes().any(|b| b.is_ascii_digit());
        let is_category = !has_digit && (vehicle_kind(kind) == "train" || routes.len() >= CATEGORY);
        routes.sort_by_key(|r| (std::cmp::Reverse(trips[*r as usize]), *r));
        let start = found.len();
        for route in routes {
            let own = &stations[route as usize];
            let is_same = |group: &(Vec<u32>, bool)| {
                let main = &stations[group.0[0] as usize];
                let common = own.iter().filter(|s| main.binary_search(s).is_ok()).count();
                common > 0 && common * 2 >= own.len().min(main.len())
            };
            match found[start..].iter_mut().find(|g| !is_category && is_same(g)) {
                Some(group) => group.0.push(route),
                None => found.push((vec![route], !is_category && !number.is_empty())),
            }
        }
    }
    found
}

/// Sorted, with the first owner of each key.
fn sorted(mut keys: Vec<(u64, u32)>) -> Vec<(u64, u32)> {
    keys.sort_unstable();
    keys.dedup_by_key(|(key, _)| *key);
    keys
}

pub fn build(state: &LiveState, today: Day, mut changes: Changes) -> (Book, Changes) {
    let t = &state.timetable;
    let reference = reference(state, today);
    let first = |part: u32| t.parts[part as usize].dataset_day.min(today);

    let mut patterns: HashMap<u32, Vec<u32>> = HashMap::new();
    for (index, pattern) in (0u32..).zip(&t.patterns) {
        patterns.entry(pattern.route).or_default().push(index);
    }
    let (mut lines, mut line_keys) = (Vec::new(), Vec::new());
    let mut line_of = vec![NONE; t.routes.len()];
    for (routes, is_line) in groups(t) {
        let page = lines.len() as u32;
        let own: Vec<u32> =
            routes.iter().filter_map(|r| patterns.get(r)).flatten().copied().collect();
        let ways = line::ways(t, &reference, &own);
        let trips = count(&total(ways.values().map(|(_, week)| week)));
        let keys = routes.iter().map(|&r| {
            line_of[r as usize] = page;
            key(Kind::Line, stem(t.text(t.routes[r as usize].id)))
        });
        let keys: Vec<u64> = keys.collect();
        line_keys.extend(keys.iter().map(|&k| (k, page)));
        // The smallest: it does not depend on the number of trips.
        let key = keys.into_iter().min().unwrap_or_default();
        let is_indexed = is_line && trips >= if changes.knows(key) { 1 } else { LINE_TRIPS };
        let part = t.routes[routes[0] as usize].part;
        let changed = if is_indexed {
            changes.note(key, line::hash(t, routes[0], &ways), first(part), today)
        } else {
            today
        };
        lines.push(Line { key, routes, trips, is_indexed, changed });
    }

    let (mut places, mut place_keys) = (Vec::new(), Vec::new());
    let mut place_of = vec![NONE; t.stops.len()];
    let mut seen = HashSet::new();
    for (index, stop) in (0u32..).zip(&t.stops).filter(|(_, s)| s.parent == NONE) {
        let page = places.len() as u32;
        place_of[index as usize] = page;
        t.platforms(index).iter().for_each(|&p| place_of[p as usize] = page);
        let calls = place::calls(t, &reference, index);
        let mut pages: Vec<u32> = calls.values().map(|(r, _)| line_of[*r as usize]).collect();
        pages.sort_unstable();
        pages.dedup();
        let departures = count(&total(calls.values().map(|(_, week)| week)));
        let key = key(Kind::Place, t.text(stop.id));
        place_keys.push((key, page));
        let is_station = stop.kinds & (TRAIN | METRO) != 0;
        // Two stations with the same name and lines: one page is enough.
        let same = (stop.part, t.text(stop.name), pages.clone());
        let is_indexed = departures > 0
            && !t.text(stop.name).is_empty()
            && (is_station
                || pages.len() >= STOP_LINES
                || departures >= STOP_DEPARTURES
                || changes.knows(key))
            && seen.insert(same);
        let changed = if is_indexed {
            let hash = place::hash(t, index, &calls);
            changes.note(key, hash, first(u32::from(stop.part)), today)
        } else {
            today
        };
        let lines = pages.len() as u16;
        places.push(Place { key, stop: index, lines, departures, is_indexed, changed });
    }
    let (place_keys, line_keys) = (sorted(place_keys), sorted(line_keys));
    let present = |key: &u64| {
        [&place_keys, &line_keys].iter().any(|k| k.binary_search_by_key(key, |(k, _)| *k).is_ok())
    };
    // One that only lost its interest is still there, without being indexed.
    let gone = changes.gone(today).into_iter().filter(|key| !present(key)).collect();
    let book = Book {
        version: t.version.clone(),
        today,
        reference,
        places,
        lines,
        place_of,
        line_of,
        place_keys,
        line_keys,
        gone,
    };
    (book, changes)
}
