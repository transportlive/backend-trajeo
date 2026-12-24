//! From what the detector knows to what is shown: both directions together, the
//! stops left out, the words of the operator.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hasher;
use std::sync::Arc;

use super::announce::notices;
use super::detector::branch::Branch;
use super::detector::geometry::{Bounds, locate, samples, to_line};
use super::detector::habits::Fnv;
use super::model::{Announcement, Detour, Gap, LineKey, MissedStop, Shown, State};
use crate::carriers::model::Alert;
use crate::core::geo::{Point5, Track};
use crate::timetable::Timetable;

/// A stop this close to the way really driven may still be served, metres.
const STILL_SERVED: f64 = 70.0;
/// Times are not told more precisely: nobody can time one vehicle with them.
const ROUND_SECONDS: i64 = 300;

fn round(time: i64) -> i64 {
    time - time.rem_euclid(ROUND_SECONDS)
}

pub fn draw(
    t: &Timetable,
    branches: &[Branch],
    alerts: &[Arc<Alert>],
    announcements: Vec<Announcement>,
) -> Shown {
    let mut groups: BTreeMap<u64, Vec<&Branch>> = BTreeMap::new();
    for branch in branches.iter().filter(|b| b.is_shown() && b.path.len() >= 2) {
        groups.entry(branch.detour).or_default().push(branch);
    }
    let mut detours: Vec<Detour> =
        groups.iter().filter_map(|(id, group)| detour(*id, group)).collect();
    detours.sort_by(|a, b| b.since.cmp(&a.since).then_with(|| a.id.cmp(&b.id)));
    let gaps = gaps(t, &mut detours);
    for detour in &mut detours {
        detour.notices = notices(t, alerts, detour);
    }
    let mut shown = Shown { tag: 0, timetable: t.version.clone(), detours, announcements, gaps };
    shown.tag = tag(&shown);
    shown
}

fn detour(id: u64, group: &[&Branch]) -> Option<Detour> {
    let ways: Vec<_> = group.iter().map(|b| b.way()).collect();
    let points = ways.iter().flat_map(|w| w.path.iter().chain(&w.skipped));
    let bounds = Bounds::of(points)?.degrees();
    // It is over when it is over in every direction.
    let state = group.iter().map(|b| b.state).min()?;
    let ended = group.iter().filter_map(|b| b.ended).max().filter(|_| state == State::Over);
    Some(Detour {
        id: format!("{id:014x}"),
        is_demo: group.iter().any(|b| b.is_demo),
        state,
        since: round(group.iter().map(|b| b.first).min()?),
        last_seen: round(group.iter().map(|b| b.last).max()?),
        ended: ended.map(round),
        trips: group.iter().map(|b| b.trips).sum(),
        ways,
        stops: Vec::new(),
        notices: Vec::new(),
        bounds,
    })
}

/// Which patterns leave out which part, and the stops of these parts.
fn gaps(t: &Timetable, detours: &mut [Detour]) -> HashMap<u32, Vec<Gap>> {
    let mut wanted: HashMap<LineKey, Vec<(usize, usize)>> = HashMap::new();
    for (at, detour) in detours.iter().enumerate().filter(|(_, d)| d.state.is_current()) {
        for (index, way) in detour.ways.iter().enumerate().filter(|(_, w)| w.state.is_current()) {
            for (line, _) in &way.lines {
                wanted.entry(line.clone()).or_default().push((at, index));
            }
        }
    }
    let mut routes: HashMap<u32, &str> = HashMap::new();
    for line in wanted.keys() {
        routes.extend(t.find_route(&line.route_id).map(|route| (route, line.route_id.as_str())));
    }
    let mut found: HashMap<u32, Vec<Gap>> = HashMap::new();
    let mut missed: Vec<BTreeMap<u32, HashSet<String>>> = vec![BTreeMap::new(); detours.len()];
    if routes.is_empty() {
        return found;
    }
    for (index, pattern) in t.patterns.iter().enumerate() {
        let Some(route_id) = routes.get(&pattern.route).filter(|_| pattern.is_straight == 0) else {
            continue;
        };
        let line = LineKey { route_id: (*route_id).to_owned(), direction: pattern.direction };
        let Some(places) = wanted.get(&line) else { continue };
        let track = Track::new(&t.shape(pattern.shape));
        for &(at, way) in places {
            let way = &detours[at].ways[way];
            let Some((from, to)) = left_out(&way.skipped, &track) else { continue };
            let is_missed = |position: &u32| {
                let along = t.along(pattern, *position);
                let point = t.stops[t.stop_at(pattern, *position) as usize].point();
                along > from && along < to && to_line(point, &way.path).0 > STILL_SERVED
            };
            let stops: Vec<u32> = (0..pattern.stop_count).filter(is_missed).collect();
            for position in &stops {
                let stop = t.stop_at(pattern, *position);
                missed[at].entry(stop).or_default().insert((*route_id).to_owned());
            }
            found.entry(index as u32).or_default().push(Gap {
                detour: at,
                from,
                to,
                missed: stops,
            });
        }
    }
    for (detour, stops) in detours.iter_mut().zip(missed) {
        detour.stops = stops
            .into_iter()
            .map(|(stop, routes)| {
                let mut routes: Vec<String> = routes.into_iter().collect();
                routes.sort();
                MissedStop { stop, routes }
            })
            .collect();
    }
    found
}

fn left_out(skipped: &[Point5], on: &Track) -> Option<(f64, f64)> {
    let track = Track::new(skipped);
    // Its ends are on the common part: another line may join the road later.
    let margin = (track.length() * 0.15).min(60.0);
    locate(&samples(&track, margin, track.length() - margin, 100.0), on, 40.0)
        .map(|(from, to)| (from - margin, to + margin))
}

/// Of everything that a reader can see.
fn tag(shown: &Shown) -> u64 {
    let mut hash = Fnv(0xcbf2_9ce4_8422_2325);
    hash.write(shown.timetable.as_bytes());
    for d in &shown.detours {
        hash.write(d.id.as_bytes());
        hash.write(d.state.name().as_bytes());
        hash.write(&d.last_seen.to_le_bytes());
        hash.write(&d.trips.to_le_bytes());
        for way in &d.ways {
            hash.write(way.state.name().as_bytes());
            for p in way.path.iter().chain(&way.skipped) {
                hash.write(&p.lat.to_le_bytes());
                hash.write(&p.lon.to_le_bytes());
            }
            for (line, _) in &way.lines {
                hash.write(line.route_id.as_bytes());
            }
        }
    }
    let notices = shown.detours.iter().flat_map(|d| &d.notices).map(|n| &n.alert);
    for alert in notices.chain(shown.announcements.iter().map(|a| &a.alert)) {
        hash.write(alert.id.as_bytes());
        for (_, text) in alert.header.0.iter().chain(alert.description.0.iter()) {
            hash.write(text.as_bytes());
        }
    }
    hash.finish()
}
