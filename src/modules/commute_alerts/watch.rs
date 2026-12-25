//! Which departure a person takes, and what the operator says of it.

use std::collections::HashSet;
use std::ops::RangeInclusive;

use super::model::Reason;
use crate::carriers::model::FeedKind;
use crate::core::time::{Day, local_day, local_minutes, service_origin};
use crate::modules::commutes::model::Commute;
use crate::modules::planner::model::{Way, WayRide};
use crate::modules::planner::service::ride_alone;
use crate::modules::vehicles::model::{FeedStatus, LiveState};
use crate::timetable::Timetable;
use crate::timetable::model::{NO_DROP_OFF, NO_PICKUP, NONE};

/// The clocks move by an hour: a time on them and the seconds since the beginning of the
/// day differ by this at most.
const CLOCK_CHANGE: i64 = 3_600;
/// As far as a journey is searched.
const DIRECT_SECONDS: i64 = 3 * 3_600;

/// A trip on a day, between two of its stops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Planned {
    pub trip: u32,
    /// Service day: the day before for a trip after midnight.
    pub service: Day,
    pub board: u32,
    pub alight: u32,
    pub leaves: i64,
    pub arrives: i64,
}

struct Question<'a> {
    from: Vec<u32>,
    to: HashSet<u32>,
    /// `None` = every line.
    routes: Option<HashSet<u32>>,
    between: RangeInclusive<i64>,
    /// What else a departure needs. Asked last.
    accepts: &'a dyn Fn(&Planned) -> bool,
}

/// The first direct departure that fits.
fn first_direct(t: &Timetable, asked: &Question) -> Option<Planned> {
    let (start, end) = (*asked.between.start(), *asked.between.end());
    let mut best: Option<Planned> = None;
    for usage in asked.from.iter().flat_map(|stop| t.stop_uses(*stop)) {
        let pattern = &t.patterns[usage.pattern as usize];
        if asked.routes.as_ref().is_some_and(|routes| !routes.contains(&pattern.route)) {
            continue;
        }
        let forbids = |position: u32, rule: u8| {
            t.pattern_rules[(pattern.first_stop + position) as usize] & rule != 0
        };
        let board = usage.position;
        let alight = (board + 1..pattern.stop_count)
            .find(|&p| asked.to.contains(&t.stop_at(pattern, p)) && !forbids(p, NO_DROP_OFF));
        let Some(alight) = alight.filter(|_| !forbids(board, NO_PICKUP)) else { continue };
        // The trips after midnight belong to the day before.
        for service in local_day(start) - 1..=local_day(end) {
            let origin = service_origin(service);
            // Sorted by their start, which comes before the departure from this stop.
            let (first, last) = (pattern.trips().start, pattern.trips().end);
            let trips = &t.trips[first as usize..last as usize];
            let count = trips.partition_point(|trip| origin + i64::from(trip.start) <= end);
            for trip in first..first + count as u32 {
                let leaves = origin + i64::from(t.departure(trip, board));
                if !asked.between.contains(&leaves) || !t.trip_runs_on(trip, service) {
                    continue;
                }
                let arrives = origin + i64::from(t.arrival(trip, alight));
                let planned = Planned { trip, service, board, alight, leaves, arrives };
                let is_better =
                    best.as_ref().is_none_or(|b| (leaves, arrives) < (b.leaves, b.arrives));
                if is_better && (asked.accepts)(&planned) {
                    best = Some(planned);
                }
            }
        }
    }
    best
}

/// The first direct departure of a day at or after a time on the clock, inside the
/// commute, whatever happens to it.
pub fn departure_of(t: &Timetable, commute: &Commute, minute: u16, day: Day) -> Option<Planned> {
    let start = service_origin(day) + i64::from(minute) * 60 - CLOCK_CHANGE;
    let end = service_origin(day) + i64::from(commute.to_minute) * 60 + CLOCK_CHANGE;
    let is_inside = |p: &Planned| {
        local_day(p.leaves) == day
            && (minute..=commute.to_minute).contains(&local_minutes(p.leaves))
    };
    first_direct(
        t,
        &Question {
            from: t.boarding(t.find_stop(&commute.from_stop)?),
            to: t.boarding(t.find_stop(&commute.to_stop)?).into_iter().collect(),
            routes: t.route_set(&commute.routes),
            between: start..=end,
            accepts: &is_inside,
        },
    )
}

/// The next departure between the same two stops that is not cancelled, without a change.
/// Much cheaper than a journey.
pub fn next_direct(state: &LiveState, (from, to): (u32, u32), time: i64) -> Option<Way> {
    let t = &state.timetable;
    // All the platforms of the station.
    let place = |stop: u32| match t.stops[stop as usize].parent {
        NONE => t.boarding(stop),
        parent => t.boarding(parent),
    };
    let runs = |p: &Planned| {
        !state.is_cancelled(p.trip, p.service)
            && !state.is_skipped(p.trip, p.service, p.board)
            && !state.is_skipped(p.trip, p.service, p.alight)
    };
    let found = first_direct(
        t,
        &Question {
            from: place(from),
            to: place(to).into_iter().collect(),
            routes: None,
            between: time..=time + DIRECT_SECONDS,
            accepts: &runs,
        },
    )?;
    Some(ride_alone(state, (found.trip, found.service), (found.board, found.alight)))
}

/// What an operator says of a trip. Only `Trouble` is a cancellation, and only `Runs`
/// takes it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The carrier never says which trips are cancelled, or not since some minutes.
    Silent,
    /// Its feed is recent and does not speak of this trip.
    Unmentioned,
    Runs,
    Trouble(Reason),
}

/// Did this carrier say lately which trips are cancelled?
pub fn speaks(state: &LiveState, carrier: &str, now: i64) -> bool {
    let is_its = |f: &&FeedStatus| f.carrier == carrier && f.kind == FeedKind::TripUpdates;
    state.feeds.iter().find(is_its).is_some_and(|feed| feed.is_fresh(now))
}

pub fn judge(state: &LiveState, planned: &Planned, now: i64) -> Verdict {
    let t = &state.timetable;
    if !speaks(state, t.carrier_of(t.route_of(planned.trip)), now) {
        return Verdict::Silent;
    }
    let Planned { trip, service, board, alight, .. } = *planned;
    let Some(said) = state.trip_state(trip, service) else {
        let is_seen = state.vehicle_of(trip, service).is_some_and(|v| !v.stale);
        return if is_seen { Verdict::Runs } else { Verdict::Unmentioned };
    };
    if said.cancelled {
        Verdict::Trouble(Reason::Trip)
    } else if state.is_skipped(trip, service, board) {
        Verdict::Trouble(Reason::Boarding)
    } else if state.is_skipped(trip, service, alight) {
        Verdict::Trouble(Reason::Alighting)
    } else {
        Verdict::Runs
    }
}

/// The same trip in the present timetable, which may be newer than what was kept.
pub fn find_again(
    t: &Timetable,
    trip_id: &str,
    (service, board, alight): (Day, u32, u32),
) -> Option<Planned> {
    let trip = t.find_trip(trip_id)?;
    if alight >= t.pattern_of(trip).stop_count {
        return None;
    }
    let origin = service_origin(service);
    Some(Planned {
        trip,
        service,
        board,
        alight,
        leaves: origin + i64::from(t.departure(trip, board)),
        arrives: origin + i64::from(t.arrival(trip, alight)),
    })
}

pub fn judge_ride(state: &LiveState, ride: &WayRide, now: i64) -> Verdict {
    let place = (ride.day, ride.board, ride.alight);
    find_again(&state.timetable, &ride.trip_id, place)
        .map_or(Verdict::Unmentioned, |planned| judge(state, &planned, now))
}
