//! One station for each place. Some operators publish the platforms of a place as
//! stations of their own, or leave some of them without a station.

use std::collections::BTreeMap;

use super::Interner;
use crate::core::geo::distance;
use crate::timetable::model::{NONE, Stop, Timetable};

/// From a platform to the closest one of the same place, and to the first one.
/// Two villages can have a stop of the same name.
const NEXT_METERS: f64 = 300.0;
const ACROSS_METERS: f64 = 500.0;
/// The largest station has 22 platforms. All the pairs of a name are compared.
const MOST: usize = 500;

fn between(a: &Stop, b: &Stop) -> f64 {
    distance(a.lat(), a.lon(), b.lat(), b.lon())
}

/// Splits stops of the same name into places. Those that come first lead.
fn split(t: &Timetable, stops: Vec<u32>) -> Vec<Vec<u32>> {
    let mut places: Vec<Vec<u32>> = Vec::new();
    let mut left = stops;
    while !left.is_empty() {
        let mut place = vec![left.remove(0)];
        let near = |a: u32, b: u32| between(&t.stops[a as usize], &t.stops[b as usize]);
        while let Some(at) = left.iter().position(|&s| {
            near(place[0], s) <= ACROSS_METERS && place.iter().any(|&p| near(p, s) <= NEXT_METERS)
        }) {
            place.push(left.remove(at));
        }
        places.push(place);
    }
    places
}

/// Gives a station to the stops of the same name that are close together. The
/// stations that it replaces keep their id and their own platforms: links to them
/// stay valid.
pub(super) fn group(
    carrier: &str,
    interner: &mut Interner,
    t: &mut Timetable,
    children: &mut Vec<Vec<u32>>,
) {
    let mut by_name: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (at, stop) in t.stops.iter().enumerate().filter(|(_, s)| s.parent == NONE) {
        by_name.entry(stop.name).or_default().push(at as u32);
    }
    for mut stops in by_name.into_values().filter(|list| (2..=MOST).contains(&list.len())) {
        // A station of the whole place leads, then the smallest id, whatever the
        // order of the file.
        stops.sort_by_key(|&s| {
            let stop = &t.stops[s as usize];
            let is_whole = stop.is_station == 1 && interner.text(stop.platform).is_empty();
            (!is_whole, interner.text(stop.id).to_owned())
        });
        for place in split(t, stops).into_iter().filter(|p| p.len() > 1) {
            let first = t.stops[place[0] as usize];
            let is_whole = first.is_station == 1 && interner.text(first.platform).is_empty();
            let station = if is_whole {
                place[0]
            } else {
                children.push(Vec::new());
                add_station(carrier, interner, t, &place)
            };
            for &stop in place.iter().filter(|&&s| s != station) {
                t.stops[stop as usize].parent = station;
                let platforms = children[stop as usize].clone();
                if t.stops[stop as usize].is_station == 0 {
                    children[station as usize].push(stop);
                }
                for &platform in &platforms {
                    t.stops[platform as usize].parent = station;
                }
                children[station as usize].extend(platforms);
            }
        }
    }
}

/// In the middle of its platforms.
fn add_station(carrier: &str, interner: &mut Interner, t: &mut Timetable, place: &[u32]) -> u32 {
    let members: Vec<Stop> = place.iter().map(|&s| t.stops[s as usize]).collect();
    let first = members[0];
    let local = interner.text(first.id);
    let local = local.strip_prefix(carrier).and_then(|id| id.strip_prefix(':')).unwrap_or(local);
    let id = format!("{carrier}:place-{local}");
    let mean = |of: fn(&Stop) -> i32| {
        (members.iter().map(|s| i64::from(of(s))).sum::<i64>() / members.len() as i64) as i32
    };
    let same = members.iter().all(|s| s.wheelchair == first.wheelchair);
    let names = t.search_names.get(place[0]).to_owned();
    t.search_names.push(&names);
    t.stops.push(Stop {
        id: interner.add(&id),
        name: first.name,
        platform: interner.add(""),
        parent: NONE,
        lat: mean(|s| s.lat),
        lon: mean(|s| s.lon),
        is_station: 1,
        wheelchair: if same { first.wheelchair } else { 0 },
        ..Stop::default()
    });
    t.stops.len() as u32 - 1
}
