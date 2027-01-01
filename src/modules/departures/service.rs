//! Finds the next departures, with what is known of their delay.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use super::announced::pair;
use super::model::Wanted;
use super::response::{Departure, DepartureList};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::limits::rate::Rule;
use crate::core::time::{Day, local_day};
use crate::modules::vehicles::model::{LiveState, Outlook};
use crate::timetable::model::NO_PICKUP;

/// Cancelled departures stay visible for a moment after their time.
const KEEP_CANCELLED: i64 = 300;

/// Nobody waits longer than this for a late bus without realtime data.
const KEEP_SCHEDULED: i64 = 60;

/// The announced vehicles are the next ones: later trips are not compared.
const ANNOUNCED_AHEAD: i64 = 5_400;

/// Who says when a vehicle is expected.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Operator,
    Computed,
    Timetable,
}

/// A trip at a stop, with the time to expect it.
struct Row {
    trip: u32,
    day: Day,
    position: u32,
    platform: u32,
    route: u32,
    scheduled: i64,
    /// The one to sort by.
    time: i64,
    source: Source,
    cancelled: bool,
    gone: bool,
}

/// A trip that may still leave from here, or `None` when it already did.
fn row(state: &LiveState, trip: u32, day: Day, position: u32, now: i64) -> Option<Row> {
    let t = &state.timetable;
    let scheduled = state.departure(trip, day, position);
    let delay = match state.outlook(trip, day, position) {
        Outlook::Passed => return None,
        Outlook::Unknown => None,
        Outlook::Delay(delay) => Some(delay),
    };
    let cancelled = state.is_cancelled(trip, day) || state.is_skipped(trip, day, position);
    let delay = delay.filter(|_| !cancelled);
    let tracked = state.vehicle_of(trip, day).is_some();
    let gone = if cancelled {
        scheduled < now - KEEP_CANCELLED
    } else {
        // Nobody sees this bus: past its time, it has left.
        !tracked && scheduled + i64::from(delay.unwrap_or(0)) < now - KEEP_SCHEDULED
    };
    // The operator may have said it for this very stop.
    let is_told = !tracked
        && state
            .trip_state(trip, day)
            .is_some_and(|s| s.observations.iter().any(|k| k.position == position));
    let pattern = t.pattern_of(trip);
    Some(Row {
        trip,
        day,
        position,
        platform: t.stop_at(pattern, position),
        route: pattern.route,
        scheduled,
        time: delay.map_or(scheduled, |d| (scheduled + i64::from(d)).max(now)),
        source: match delay {
            Some(_) if is_told => Source::Operator,
            Some(_) => Source::Computed,
            None => Source::Timetable,
        },
        cancelled,
        gone,
    })
}

/// Where the operator announces the vehicles of a line, its times replace ours.
fn announce(state: &LiveState, rows: &mut [Row], now: i64) {
    rows.sort_unstable_by_key(|r| (r.platform, r.route, r.scheduled, r.trip));
    for group in rows.chunk_by_mut(|a, b| (a.platform, a.route) == (b.platform, b.route)) {
        let Some(passages) = state.passages.get(&(group[0].platform, group[0].route)) else {
            continue;
        };
        let coming: Vec<(i64, bool)> =
            passages.iter().copied().filter(|(time, _)| *time >= now - KEEP_SCHEDULED).collect();
        let near = group.partition_point(|r| r.scheduled <= now + ANNOUNCED_AHEAD);
        let group = &mut group[..near];
        let scheduled: Vec<i64> = group.iter().map(|r| r.scheduled).collect();
        let times: Vec<i64> = coming.iter().map(|(time, _)| *time).collect();
        let Some((first, skipped, count)) = pair(&scheduled, &times) else { continue };
        // Those before the next vehicle have left, or will not come.
        group[..first].iter_mut().for_each(|r| r.gone = true);
        for (row, (time, measured)) in group[first..].iter_mut().zip(&coming[skipped..]).take(count)
        {
            row.gone = false;
            if *measured {
                row.time = (*time).max(now);
                row.source = Source::Operator;
            }
        }
    }
}

/// Keeps one row for each trip: at the first of the platforms.
fn keep_once(rows: &mut Vec<Row>, platforms: &[u32]) {
    let rank: HashMap<u32, usize> = platforms.iter().enumerate().map(|(i, p)| (*p, i)).collect();
    let rank = |row: &Row| rank.get(&row.platform).copied().unwrap_or(usize::MAX);
    rows.sort_by_key(|row| (row.trip, row.day, rank(row), row.position));
    rows.dedup_by_key(|row| (row.trip, row.day));
}

/// Blocking: some milliseconds for a large station.
pub fn next_departures(state: &LiveState, now: i64, wanted: &Wanted) -> Vec<Departure> {
    let (platforms, limit) = (wanted.platforms, wanted.limit);
    let t = &state.timetable;
    let today = local_day(now);
    let mut found: Vec<Row> = Vec::new();
    for day in [today - 1, today, today + 1] {
        // Tomorrow matters only when today is not enough.
        if day > today {
            let coming = found.iter().filter(|r| !r.gone);
            let count = if wanted.is_once {
                coming.map(|r| (r.trip, r.day)).collect::<HashSet<_>>().len()
            } else {
                coming.count()
            };
            if count >= limit {
                break;
            }
        }
        let trips = state.days.get(t, day);
        for &platform in platforms {
            for usage in t.stop_uses(platform) {
                let pattern = &t.patterns[usage.pattern as usize];
                let position = usage.position;
                let no_pickup =
                    t.pattern_rules[(pattern.first_stop + position) as usize] & NO_PICKUP != 0;
                let is_last = position + 1 == pattern.stop_count;
                if no_pickup || is_last || !(wanted.is_line)(pattern.route) {
                    continue;
                }
                let is_announced = state.passages.contains_key(&(platform, pattern.route));
                for &trip in trips.of(usage.pattern) {
                    // At most 3 h late or 30 min early: skip the rest cheaply.
                    if state.departure(trip, day, position) < now - 10_800 {
                        continue;
                    }
                    let row = row(state, trip, day, position, now);
                    found.extend(row.filter(|r| !r.gone || is_announced));
                }
            }
        }
    }
    if !state.passages.is_empty() {
        announce(state, &mut found, now);
    }
    found.retain(|r| !r.gone);
    if wanted.is_once {
        keep_once(&mut found, platforms);
    }
    found.sort_unstable_by_key(|r| (r.time, r.trip));
    found.truncate(limit);
    found.iter().map(|row| view(state, row)).collect()
}

fn view(state: &LiveState, row: &Row) -> Departure {
    let t = &state.timetable;
    let route = &t.routes[row.route as usize];
    let stop = &t.stops[state.stop_served(row.trip, row.day, row.position) as usize];
    Departure {
        carrier_id: t.carrier_of(route).to_owned(),
        route_id: t.text(route.id).to_owned(),
        trip_id: t.trip_id(row.trip),
        headsign: t.text(t.trips[row.trip as usize].headsign).to_owned(),
        stop_id: t.text(stop.id).to_owned(),
        platform: Some(t.text(stop.platform)).filter(|p| !p.is_empty()).map(str::to_owned),
        scheduled: row.scheduled,
        expected: (row.source != Source::Timetable).then_some(row.time),
        source: match row.source {
            Source::Operator => "operator",
            Source::Computed => "computed",
            Source::Timetable => "timetable",
        },
        cancelled: row.cancelled,
        live: state.vehicle_of(row.trip, row.day).is_some_and(|v| !v.stale),
        vehicle_handle: state.shown_for(row.trip, row.day).map(|v| v.handle),
    }
}

/// A large station has hundreds of variants, read for three days: away from the
/// threads that serve everyone.
pub async fn list(app: &App, client: &Client, id: &str, limit: usize) -> ApiResult<DepartureList> {
    client.check(app, Rule::Departures)?;
    let state = app.state();
    let stop = state.timetable.find_stop(id).ok_or_else(|| ApiError::not_found("unknown stop"))?;
    if let Some(carrier) = app.carriers.owner(id) {
        app.pulse.look_at(carrier.profile().id, real_now());
    }
    let now = app.clock.now();
    let work = move |_: &AtomicBool| {
        let platforms = state.timetable.boarding(stop);
        let wanted = Wanted { platforms: &platforms, limit, is_line: &|_| true, is_once: false };
        let items = next_departures(&state, now, &wanted);
        DepartureList { feed_time: state.feed_time, items }
    };
    app.list_slots.try_run(PATIENCE, work).await?.ok_or_else(ApiError::busy)
}
