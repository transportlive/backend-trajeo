//! From a request to complete itineraries: access walks, several departures,
//! dominated results removed, legs described for the app.

mod way;

pub use way::{first_way, ride_alone};

use super::model::{Position, Request};
use super::raptor::{Query, Ride, solve, walk_seconds};
use super::response::{Call, Itinerary, Leg, Place};
use super::scratch::Scratch;
use crate::carriers::merge::WALK_DETOUR;
use crate::carriers::selection::vehicle_kind;
use crate::core::geo::{Point5, distance, encode_polyline, slice_shape};
use crate::modules::vehicles::model::{LiveState, Outlook};

pub const DEFAULT_WALK_METERS: u32 = 1_000;
pub const MAX_WALK_METERS: u32 = 3_000;
const MAX_RESULTS: usize = 5;
/// Different departures after which no further search is worth its time.
const ENOUGH: usize = 3;
/// Departures looked at per request; each one is after the best result so far.
const MAX_SEARCHES: usize = 5;
/// Longer trips are not proposed.
const MAX_DURATION: i64 = 6 * 3600;
/// Someone who wants to be there at 20:00 has no use for a bus of the morning,
/// even less of the day before.
const MAX_EARLY: i64 = 12 * 3600;
/// A longer wait at a change is worth a second look.
const LONG_WAIT: i64 = 6 * 60;

fn walk_meters(a: Position, lat: f64, lon: f64) -> u32 {
    (distance(a.lat, a.lon, lat, lon) * WALK_DETOUR).round() as u32
}

/// Served stops within walking reach.
fn stops_near(state: &LiveState, position: Position, limit: u32) -> Vec<(u32, u32)> {
    let t = &state.timetable;
    let reach = f64::from(limit) / WALK_DETOUR / 111_195.0 * 1e6;
    let lat = position.lat * 1e6;
    (0..t.stops.len() as u32)
        .filter(|&i| (f64::from(t.stops[i as usize].lat) - lat).abs() <= reach)
        .filter(|&i| !t.stop_uses(i).is_empty())
        .filter_map(|i| {
            let stop = &t.stops[i as usize];
            let meters = walk_meters(position, stop.lat(), stop.lon());
            (meters <= limit).then_some((i, meters))
        })
        .collect()
}

/// A journey as rides with its walks, before the details are written.
struct Candidate {
    rides: Vec<Ride>,
    access: u32,
    egress: u32,
    departure: i64,
    arrival: i64,
}

impl Candidate {
    /// Longest wait between two rides.
    fn wait(&self) -> i64 {
        self.rides.windows(2).map(|w| w[1].departure - w[0].arrival).max().unwrap_or(0)
    }

    /// At least as good in every respect.
    fn covers(&self, other: &Self) -> bool {
        self.departure >= other.departure
            && self.arrival <= other.arrival
            && self.rides.len() <= other.rides.len()
    }
}

/// Leaves out the journeys that another one beats in every respect.
fn undominated(found: Vec<Candidate>) -> Vec<Candidate> {
    let mut kept: Vec<Candidate> = Vec::new();
    for candidate in found {
        if !kept.iter().any(|k| k.covers(&candidate)) {
            kept.retain(|k| !candidate.covers(k));
            kept.push(candidate);
        }
    }
    kept
}

pub fn plan(state: &LiveState, request: &Request, scratch: &mut Scratch) -> Vec<Itinerary> {
    let found = find(state, request, scratch);
    found.into_iter().map(|c| describe(state, request, c)).collect()
}

/// The best journeys, in the order of the answer.
fn find(state: &LiveState, request: &Request, scratch: &mut Scratch) -> Vec<Candidate> {
    let t = &state.timetable;
    let origins = stops_near(state, request.from, request.max_walk_meters);
    let destinations = stops_near(state, request.to, request.max_walk_meters);
    let mut found: Vec<Candidate> = Vec::new();
    let direct = walk_meters(request.from, request.to.lat, request.to.lon);
    if direct <= request.max_walk_meters {
        let seconds = i64::from(walk_seconds(direct));
        let departure = if request.arrive_by { request.time - seconds } else { request.time };
        found.push(Candidate {
            rides: Vec::new(),
            access: direct,
            egress: 0,
            departure,
            arrival: departure + seconds,
        });
    }

    let meters_to = |list: &[(u32, u32)], stop: u32| {
        list.iter().find(|(s, _)| *s == stop).map_or(0, |(_, meters)| *meters)
    };
    let allowed = request.selection.routes(t);
    let mut search = |time: i64, arrive_by: bool, limit: Option<i64>| -> Vec<Candidate> {
        let query = Query {
            state,
            time,
            arrive_by,
            limit,
            origins: &origins,
            destinations: &destinations,
            allowed: allowed.as_deref(),
            from: (request.from.lat, request.from.lon),
            to: (request.to.lat, request.to.lon),
        };
        let journeys = solve(&query, scratch).into_iter().filter(|rides| !rides.is_empty());
        let candidates = journeys.map(|rides| {
            let (first, last) = (rides[0], rides[rides.len() - 1]);
            let access = meters_to(&origins, t.stop_at(t.pattern_of(first.trip), first.board));
            let egress = meters_to(&destinations, t.stop_at(t.pattern_of(last.trip), last.alight));
            Candidate {
                departure: first.departure - i64::from(walk_seconds(access)),
                arrival: last.arrival + i64::from(walk_seconds(egress)),
                rides,
                access,
                egress,
            }
        });
        candidates.collect()
    };
    let mut time = request.time;
    for _ in 0..MAX_SEARCHES {
        if origins.is_empty() || destinations.is_empty() {
            break;
        }
        let mut batch = search(time, request.arrive_by, None);
        // Nobody leaves later than the latest departure found, so a journey of
        // an acceptable length arrives before this. The other way round too.
        let bound = if request.arrive_by {
            batch.iter().map(|c| c.departure + MAX_DURATION).max()
        } else {
            batch.iter().map(|c| c.arrival - MAX_DURATION).min()
        };
        // A search towards an arrival takes the latest bus at every change, and
        // one from a departure the earliest: both can put hours between two
        // buses. Searching back from the end that was found removes the wait.
        let mut loose: Vec<i64> = batch
            .iter()
            .filter(|c| c.wait() > LONG_WAIT)
            .map(|c| if request.arrive_by { c.departure } else { c.arrival })
            .collect();
        loose.sort_unstable();
        loose.dedup();
        for end in loose {
            batch.extend(search(end, !request.arrive_by, Some(time)).into_iter().filter(|c| {
                if request.arrive_by { c.arrival <= time } else { c.departure >= time }
            }));
        }
        batch.retain(|c| {
            c.arrival - c.departure <= MAX_DURATION
                && (!request.arrive_by || c.arrival >= request.time - MAX_EARLY)
        });
        // Next search: right after the last moment to leave for the earliest
        // arrival, or right before the first arrival of the latest departure.
        // Leaving a minute after any other journey would only find the same
        // train again, reached by another bus.
        let next = if request.arrive_by {
            batch.iter().map(|c| (-c.departure, c.arrival)).min().map(|(_, arrival)| arrival - 60)
        } else {
            let best = batch.iter().map(|c| (c.arrival, -c.departure)).min();
            best.map(|(_, departure)| 60 - departure)
        };
        found.extend(batch);
        found = undominated(found);
        // Two ways to catch the same train are one departure.
        let mut ends: Vec<i64> = found
            .iter()
            .filter(|c| !c.rides.is_empty())
            .map(|c| if request.arrive_by { c.departure } else { c.arrival })
            .collect();
        ends.sort_unstable();
        ends.dedup();
        if ends.len() >= ENOUGH {
            break;
        }
        let Some(next) = next.or(bound) else { break };
        time = if request.arrive_by { next.min(time - 60) } else { next.max(time + 60) };
        // Further away only as long as there is nothing to propose.
        let reach = if found.is_empty() { MAX_EARLY } else { MAX_DURATION };
        if (time - request.time).abs() > reach {
            break;
        }
    }

    // Tomorrow's buses are only an answer when there is nothing sooner.
    let is_soon = |c: &Candidate| c.departure - request.time <= MAX_DURATION;
    if found.iter().any(is_soon) {
        found.retain(is_soon);
    }

    let mut kept = undominated(found);
    if request.arrive_by {
        kept.sort_by_key(|c| (-c.departure, c.rides.len()));
    } else {
        kept.sort_by_key(|c| (c.arrival, c.rides.len()));
    }
    kept.truncate(MAX_RESULTS);
    kept
}

/// A stop with its platform: a walk of no length is a change of platform.
fn stop_place(state: &LiveState, stop: u32) -> Place {
    let t = &state.timetable;
    let stop = &t.stops[stop as usize];
    Place {
        name: Some(t.text(stop.name).to_owned()),
        stop_id: Some(t.text(stop.id).to_owned()),
        platform: Some(t.text(stop.platform)).filter(|p| !p.is_empty()).map(str::to_owned),
        lat: stop.lat(),
        lon: stop.lon(),
    }
}

/// Where a vehicle stops, even when its platform changed.
fn served_place(state: &LiveState, ride: &Ride, position: u32) -> Place {
    stop_place(state, state.stop_served(ride.trip, ride.day, position))
}

fn free_place(position: Position) -> Place {
    Place { name: None, stop_id: None, platform: None, lat: position.lat, lon: position.lon }
}

fn walk_leg(from: Place, to: Place, departure: i64, meters: u32) -> Leg {
    let line = [Point5::from_degrees(from.lat, from.lon), Point5::from_degrees(to.lat, to.lon)];
    Leg {
        mode: "walk",
        carrier_id: None,
        from,
        to,
        departure,
        arrival: departure + i64::from(walk_seconds(meters)),
        scheduled_departure: None,
        scheduled_arrival: None,
        route_id: None,
        trip_id: None,
        headsign: None,
        vehicle_handle: None,
        walk_meters: Some(meters),
        stops: Vec::new(),
        shape: Some(encode_polyline(&line)),
        delay: None,
    }
}

fn ride_leg(state: &LiveState, ride: &Ride) -> Leg {
    let t = &state.timetable;
    let pattern = t.pattern_of(ride.trip);
    let route = &t.routes[pattern.route as usize];
    let expected =
        |position: u32, scheduled: i64| match state.outlook(ride.trip, ride.day, position) {
            Outlook::Delay(delay) => Some(scheduled + i64::from(delay)),
            _ => None,
        };
    let stops = (ride.board..=ride.alight)
        .filter(|&p| !state.is_skipped(ride.trip, ride.day, p))
        .map(|p| {
            let stop = &t.stops[state.stop_served(ride.trip, ride.day, p) as usize];
            let scheduled = if p == ride.alight {
                state.arrival(ride.trip, ride.day, p)
            } else {
                state.departure(ride.trip, ride.day, p)
            };
            Call {
                stop_id: t.text(stop.id).to_owned(),
                name: t.text(stop.name).to_owned(),
                lat: stop.lat(),
                lon: stop.lon(),
                scheduled,
                expected: expected(p, scheduled),
            }
        })
        .collect();
    let (from, to) = (t.along(pattern, ride.board), t.along(pattern, ride.alight));
    let scheduled_departure = state.departure(ride.trip, ride.day, ride.board);
    Leg {
        mode: vehicle_kind(route.kind),
        carrier_id: Some(t.carrier_of(route).to_owned()),
        from: served_place(state, ride, ride.board),
        to: served_place(state, ride, ride.alight),
        departure: ride.departure,
        arrival: ride.arrival,
        scheduled_departure: Some(scheduled_departure),
        scheduled_arrival: Some(state.arrival(ride.trip, ride.day, ride.alight)),
        route_id: Some(t.text(route.id).to_owned()),
        trip_id: Some(t.trip_id(ride.trip)),
        headsign: Some(t.text(t.trips[ride.trip as usize].headsign).to_owned()),
        vehicle_handle: state.shown_for(ride.trip, ride.day).map(|v| v.handle),
        walk_meters: None,
        stops,
        shape: t
            .published_shape(pattern)
            .map(|line| encode_polyline(&slice_shape(&line, from, to))),
        delay: expected(ride.board, scheduled_departure).map(|e| (e - scheduled_departure) as i32),
    }
}

fn describe(state: &LiveState, request: &Request, candidate: Candidate) -> Itinerary {
    let t = &state.timetable;
    let mut legs: Vec<Leg> = Vec::new();
    let mut walked = candidate.access + candidate.egress;
    if candidate.rides.is_empty() {
        let (from, to) = (free_place(request.from), free_place(request.to));
        legs.push(walk_leg(from, to, candidate.departure, candidate.access));
    }
    let mut previous: Option<(u32, &Ride)> = None;
    for (index, ride) in candidate.rides.iter().enumerate() {
        let pattern = t.pattern_of(ride.trip);
        let board = t.stop_at(pattern, ride.board);
        if index == 0 {
            let to = served_place(state, ride, ride.board);
            legs.push(walk_leg(
                free_place(request.from),
                to,
                candidate.departure,
                candidate.access,
            ));
        }
        if let Some((stop, last)) = previous.filter(|(stop, _)| *stop != board) {
            let meters =
                t.stop_transfers(stop).iter().find(|l| l.to == board).map_or(0, |l| l.meters);
            walked += meters;
            let from = served_place(state, last, last.alight);
            legs.push(walk_leg(from, served_place(state, ride, ride.board), last.arrival, meters));
        }
        legs.push(ride_leg(state, ride));
        previous = Some((t.stop_at(pattern, ride.alight), ride));
    }
    if let Some((_, last)) = previous {
        let from = served_place(state, last, last.alight);
        legs.push(walk_leg(from, free_place(request.to), last.arrival, candidate.egress));
    }
    let mut carriers: Vec<String> = Vec::new();
    for id in legs.iter().filter_map(|leg| leg.carrier_id.as_ref()) {
        if !carriers.contains(id) {
            carriers.push(id.clone());
        }
    }
    Itinerary {
        carriers,
        departure: candidate.departure,
        arrival: candidate.arrival,
        transfers: (candidate.rides.len() as u32).saturating_sub(1),
        walk_meters: walked,
        legs,
    }
}

#[cfg(test)]
mod tests;
