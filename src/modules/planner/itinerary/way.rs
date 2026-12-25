//! The first journey after a moment, in a form that can be kept and checked later.

use super::{Candidate, find};
use crate::carriers::selection::{Selection, vehicle_kind};
use crate::core::time::Day;
use crate::modules::planner::model::{Position, Request, Way, WayRide, WayStop};
use crate::modules::planner::raptor::Ride;
use crate::modules::planner::scratch::Scratch;
use crate::modules::vehicles::model::LiveState;

/// Far enough for another stop of the same place or the next street.
const WALK_METERS: u32 = 800;
/// Who waits at a stop has no use for a departure of the evening.
const MAX_WAIT: i64 = 3 * 3_600;

/// The journey with a vehicle that arrives first between two stops, on any line, leaving
/// at `time` or later. What the operators cancelled is left out.
pub fn first_way(
    state: &LiveState,
    (from, to): (u32, u32),
    time: i64,
    scratch: &mut Scratch,
) -> Option<Way> {
    let place = |stop: u32| {
        let stop = &state.timetable.stops[stop as usize];
        Position { lat: stop.lat(), lon: stop.lon() }
    };
    let request = Request {
        from: place(from),
        to: place(to),
        time,
        arrive_by: false,
        max_walk_meters: WALK_METERS,
        selection: Selection::default(),
    };
    let found = find(state, &request, scratch).into_iter();
    let first = found.filter(|c| !c.rides.is_empty()).min_by_key(|c| (c.arrival, -c.departure))?;
    (first.departure - time <= MAX_WAIT).then(|| describe(state, &first))
}

pub fn ride_alone(state: &LiveState, (trip, day): (u32, Day), (board, alight): (u32, u32)) -> Way {
    let departure = state.departure(trip, day, board);
    let arrival = state.arrival(trip, day, alight);
    let ride = Ride { trip, day, board, alight, departure, arrival };
    Way { departure, arrival, walk_meters: 0, rides: vec![describe_ride(state, &ride)] }
}

fn describe(state: &LiveState, candidate: &Candidate) -> Way {
    Way {
        departure: candidate.departure,
        arrival: candidate.arrival,
        walk_meters: candidate.access + candidate.egress,
        rides: candidate.rides.iter().map(|ride| describe_ride(state, ride)).collect(),
    }
}

fn describe_ride(state: &LiveState, ride: &Ride) -> WayRide {
    let t = &state.timetable;
    let route = t.route_of(ride.trip);
    let stop = |position: u32| {
        let stop = &t.stops[state.stop_served(ride.trip, ride.day, position) as usize];
        WayStop {
            id: t.text(stop.id).to_owned(),
            name: t.text(stop.name).to_owned(),
            platform: Some(t.text(stop.platform)).filter(|p| !p.is_empty()).map(str::to_owned),
        }
    };
    WayRide {
        kind: vehicle_kind(route.kind).to_owned(),
        carrier: t.carrier_of(route).to_owned(),
        route_id: t.text(route.id).to_owned(),
        line: t.text(route.short_name).to_owned(),
        headsign: t.text(t.trips[ride.trip as usize].headsign).to_owned(),
        trip_id: t.trip_id(ride.trip),
        day: ride.day,
        board: ride.board,
        alight: ride.alight,
        departure: ride.departure,
        arrival: ride.arrival,
        from: stop(ride.board),
        to: stop(ride.alight),
    }
}
