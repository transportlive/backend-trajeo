//! From a request to complete itineraries: access walks, several departures,
//! dominated results removed, legs described for the app.

use serde::{Deserialize, Serialize};

use super::raptor::{Query, Ride, Scratch, solve, walk_seconds};
use crate::geo::{Point5, distance, encode_polyline, slice_shape};
use crate::gtfs::build::WALK_DETOUR;
use crate::live::engine::{LiveState, Outlook};

pub const DEFAULT_WALK_METERS: u32 = 1_000;
pub const MAX_WALK_METERS: u32 = 3_000;
const MAX_RESULTS: usize = 5;
/// Searches per request; each one starts just after the best result so far.
const MAX_SEARCHES: usize = 4;
/// Longer trips are not proposed.
const MAX_DURATION: i64 = 6 * 3600;
/// Someone who wants to be there at 20:00 has no use for a bus of the morning,
/// even less of the day before.
const MAX_EARLY: i64 = 12 * 3600;
/// A longer wait at a change is worth a second look.
const LONG_WAIT: i64 = 20 * 60;

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Position {
    pub lat: f64,
    pub lon: f64,
}

impl Position {
    pub fn is_valid(&self) -> bool {
        (-90.0..=90.0).contains(&self.lat) && (-180.0..=180.0).contains(&self.lon)
    }
}

pub struct Request {
    pub from: Position,
    pub to: Position,
    pub time: i64,
    pub arrive_by: bool,
    pub max_walk_meters: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub name: Option<String>,
    pub stop_id: Option<String>,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    pub stop_id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub scheduled: i64,
    pub expected: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Leg {
    pub mode: &'static str,
    pub from: Place,
    pub to: Place,
    pub departure: i64,
    pub arrival: i64,
    pub scheduled_departure: Option<i64>,
    pub scheduled_arrival: Option<i64>,
    pub route_id: Option<String>,
    pub trip_id: Option<String>,
    pub headsign: Option<String>,
    pub vehicle_handle: Option<u32>,
    pub walk_meters: Option<u32>,
    pub stops: Vec<Call>,
    pub shape: String,
    pub delay: Option<i32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Itinerary {
    pub departure: i64,
    pub arrival: i64,
    pub transfers: u32,
    pub walk_meters: u32,
    pub legs: Vec<Leg>,
}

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

/// A journey as bus legs with its walks, before the details are written.
struct Candidate {
    rides: Vec<Ride>,
    access: u32,
    egress: u32,
    departure: i64,
    arrival: i64,
}

impl Candidate {
    /// Longest wait between two buses.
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

pub fn plan(state: &LiveState, request: &Request, scratch: &mut Scratch) -> Vec<Itinerary> {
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
    let mut search = |time: i64, arrive_by: bool| -> Vec<Candidate> {
        let query =
            Query { state, time, arrive_by, origins: &origins, destinations: &destinations };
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
        let mut batch = search(time, request.arrive_by);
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
            batch.extend(search(end, !request.arrive_by).into_iter().filter(|c| {
                if request.arrive_by { c.arrival <= time } else { c.departure >= time }
            }));
        }
        batch.retain(|c| {
            c.arrival - c.departure <= MAX_DURATION
                && (!request.arrive_by || c.arrival >= request.time - MAX_EARLY)
        });
        // Next search: right after the first departure found, or right before
        // the last arrival.
        let next = if request.arrive_by {
            batch.iter().map(|c| c.arrival - 60).max()
        } else {
            batch.iter().map(|c| c.departure + 60).min()
        };
        found.extend(batch);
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

    let mut kept: Vec<Candidate> = Vec::new();
    for candidate in found {
        if !kept.iter().any(|k| k.covers(&candidate)) {
            kept.retain(|k| !candidate.covers(k));
            kept.push(candidate);
        }
    }
    if request.arrive_by {
        kept.sort_by_key(|c| (-c.departure, c.rides.len()));
    } else {
        kept.sort_by_key(|c| (c.arrival, c.rides.len()));
    }
    kept.truncate(MAX_RESULTS);
    kept.into_iter().map(|c| describe(state, request, c)).collect()
}

fn stop_place(state: &LiveState, stop: u32) -> Place {
    let t = &state.timetable;
    let stop = &t.stops[stop as usize];
    Place {
        name: Some(t.text(stop.name).to_owned()),
        stop_id: Some(t.text(stop.id).to_owned()),
        lat: stop.lat(),
        lon: stop.lon(),
    }
}

fn free_place(position: Position) -> Place {
    Place { name: None, stop_id: None, lat: position.lat, lon: position.lon }
}

fn walk_leg(from: Place, to: Place, departure: i64, meters: u32) -> Leg {
    let line = [Point5::from_degrees(from.lat, from.lon), Point5::from_degrees(to.lat, to.lon)];
    Leg {
        mode: "walk",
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
        shape: encode_polyline(&line),
        delay: None,
    }
}

fn bus_leg(state: &LiveState, ride: &Ride) -> Leg {
    let t = &state.timetable;
    let pattern = t.pattern_of(ride.trip);
    let expected =
        |position: u32, scheduled: i64| match state.outlook(ride.trip, ride.day, position) {
            Outlook::Delay(delay) => Some(scheduled + i64::from(delay)),
            _ => None,
        };
    let stops = (ride.board..=ride.alight)
        .filter(|&p| !state.is_skipped(ride.trip, ride.day, p))
        .map(|p| {
            let stop = &t.stops[t.stop_at(pattern, p) as usize];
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
        mode: "bus",
        from: stop_place(state, t.stop_at(pattern, ride.board)),
        to: stop_place(state, t.stop_at(pattern, ride.alight)),
        departure: ride.departure,
        arrival: ride.arrival,
        scheduled_departure: Some(scheduled_departure),
        scheduled_arrival: Some(state.arrival(ride.trip, ride.day, ride.alight)),
        route_id: Some(t.text(t.routes[pattern.route as usize].id).to_owned()),
        trip_id: Some(t.trip_id(ride.trip)),
        headsign: Some(t.text(t.trips[ride.trip as usize].headsign).to_owned()),
        vehicle_handle: state.vehicle_of(ride.trip, ride.day).map(|v| v.handle),
        walk_meters: None,
        stops,
        shape: encode_polyline(&slice_shape(&t.shape(pattern.shape), from, to)),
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
    let mut previous: Option<(u32, i64)> = None;
    for (index, ride) in candidate.rides.iter().enumerate() {
        let pattern = t.pattern_of(ride.trip);
        let board = t.stop_at(pattern, ride.board);
        if index == 0 {
            let to = stop_place(state, board);
            legs.push(walk_leg(
                free_place(request.from),
                to,
                candidate.departure,
                candidate.access,
            ));
        }
        if let Some((stop, arrival)) = previous.filter(|(stop, _)| *stop != board) {
            let meters =
                t.stop_transfers(stop).iter().find(|l| l.to == board).map_or(0, |l| l.meters);
            walked += meters;
            legs.push(walk_leg(stop_place(state, stop), stop_place(state, board), arrival, meters));
        }
        legs.push(bus_leg(state, ride));
        previous = Some((t.stop_at(pattern, ride.alight), ride.arrival));
    }
    if let Some((stop, arrival)) = previous {
        let from = stop_place(state, stop);
        legs.push(walk_leg(from, free_place(request.to), arrival, candidate.egress));
    }
    Itinerary {
        departure: candidate.departure,
        arrival: candidate.arrival,
        transfers: (candidate.rides.len() as u32).saturating_sub(1),
        walk_meters: walked,
        legs,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::feed::parse::{Observation, RawTripUpdate};
    use crate::live::engine::Engine;
    use crate::testing::{DAY, line_timetable};
    use crate::time::{Day, service_origin};

    fn at(day: Day, hour: i64, minute: i64) -> i64 {
        service_origin(day) + hour * 3600 + minute * 60
    }

    fn update(trip: &str, cancelled: bool, delay: Option<(u32, i32, i64)>) -> RawTripUpdate {
        RawTripUpdate {
            trip_id: trip.into(),
            day: DAY,
            cancelled,
            observations: delay
                .map(|(sequence, delay, time)| Observation { sequence, delay, time })
                .into_iter()
                .collect(),
            skipped: vec![],
        }
    }

    fn state(now: i64, updates: Vec<RawTripUpdate>) -> Arc<LiveState> {
        let mut engine = Engine::new(Arc::new(line_timetable()), Arc::default());
        engine.set_updates(updates);
        engine.set_vehicles(now, vec![]);
        engine.refresh(now)
    }

    /// From near A to near the hospital (F).
    fn ask(state: &LiveState, time: i64, arrive_by: bool) -> Vec<Itinerary> {
        let request = Request {
            from: Position { lat: 50.0005, lon: 4.0 },
            to: Position { lat: 50.0505, lon: 4.02 },
            time,
            arrive_by,
            max_walk_meters: 600,
        };
        let t = &state.timetable;
        plan(state, &request, &mut Scratch::new(t.stops.len(), t.patterns.len()))
    }

    fn trips(itinerary: &Itinerary) -> Vec<&str> {
        itinerary.legs.iter().filter_map(|l| l.trip_id.as_deref()).collect()
    }

    #[test]
    fn journey_with_a_change_on_foot() {
        let now = at(DAY, 7, 50);
        let state = state(now, vec![]);
        let results = ask(&state, now, false);
        assert_eq!(results.len(), 2);
        let first = &results[0];
        assert_eq!(trips(first), ["1-A", "3-A"]);
        assert_eq!((first.transfers, first.legs.len()), (1, 5));
        let modes: Vec<_> = first.legs.iter().map(|l| l.mode).collect();
        assert_eq!(modes, ["walk", "bus", "walk", "bus", "walk"]);
        // One leaves just in time for the 08:00 bus, not at 07:50.
        assert_eq!(first.legs[1].departure, at(DAY, 8, 0));
        assert_eq!(
            first.departure,
            at(DAY, 8, 0) - i64::from(walk_seconds(first.legs[0].walk_meters.unwrap()))
        );
        assert_eq!(first.legs[3].arrival, at(DAY, 8, 17));
        assert!(first.legs.windows(2).all(|w| w[0].arrival <= w[1].departure));
        assert_eq!(first.legs[1].stops.len(), 3);
        assert_eq!(first.legs[1].delay, None);
        assert_eq!(trips(&results[1]), ["2-A", "4-A"]);
    }

    #[test]
    fn delays_break_connections() {
        let now = at(DAY, 7, 59);
        // The 08:00 bus is seen 10 min late at its first stop.
        let late = update("1-A", false, Some((1, 600, at(DAY, 8, 10))));
        let state = state(now, vec![late]);
        let results = ask(&state, at(DAY, 7, 50), false);
        assert_eq!(*trips(&results[0]).last().unwrap(), "4-A");
    }

    #[test]
    fn cancelled_trips_are_not_proposed() {
        let now = at(DAY, 7, 50);
        let state = state(now, vec![update("1-A", true, None)]);
        let results = ask(&state, now, false);
        assert_eq!(results.len(), 1);
        assert_eq!(trips(&results[0]), ["2-A", "4-A"]);
    }

    #[test]
    fn arrive_by_returns_the_latest_departure() {
        let now = at(DAY, 7, 0);
        let state = state(now, vec![]);
        let results = ask(&state, at(DAY, 9, 0), true);
        assert_eq!(trips(&results[0]), ["2-A", "4-A"]);
        assert_eq!(trips(&results[1]), ["1-A", "3-A"]);
        // 08:47 at the stop plus the walk: too late for 08:47.
        let tight = ask(&state, at(DAY, 8, 47), true);
        assert_eq!(trips(&tight[0]), ["1-A", "3-A"]);
        assert_eq!(tight[0].legs[1].departure, at(DAY, 8, 0));
    }

    #[test]
    fn night_buses_belong_to_the_previous_service_day() {
        // Thursday 00:50: the 25:00 bus of Wednesday leaves at 01:00.
        let now = at(DAY + 1, 0, 50);
        let state = state(now, vec![]);
        let request = Request {
            from: Position { lat: 50.0, lon: 4.0 },
            to: Position { lat: 50.0, lon: 4.03 },
            time: now,
            arrive_by: false,
            max_walk_meters: 300,
        };
        let t = &state.timetable;
        let results = plan(&state, &request, &mut Scratch::new(t.stops.len(), t.patterns.len()));
        assert_eq!(trips(&results[0]), ["1-N"]);
        assert_eq!(results[0].legs[1].departure, at(DAY + 1, 1, 0));
    }

    #[test]
    fn short_distances_are_walked_and_scratch_is_reusable() {
        let now = at(DAY, 7, 50);
        let state = state(now, vec![]);
        let t = &state.timetable;
        let mut scratch = Scratch::new(t.stops.len(), t.patterns.len());
        let request = |lon| Request {
            from: Position { lat: 50.0, lon: 4.0 },
            to: Position { lat: 50.0, lon },
            time: now,
            arrive_by: false,
            max_walk_meters: 600,
        };
        let walk = plan(&state, &request(4.003), &mut scratch);
        assert_eq!((walk.len(), walk[0].legs[0].mode), (1, "walk"));
        let bus = plan(&state, &request(4.03), &mut scratch);
        assert_eq!(trips(&bus[0]), ["1-A"]);
        let again = plan(&state, &request(4.03), &mut scratch);
        assert_eq!(bus[0].arrival, again[0].arrival);
        let nowhere = Request { to: Position { lat: 50.4, lon: 4.9 }, ..request(4.0) };
        assert!(plan(&state, &nowhere, &mut scratch).is_empty());
    }

    #[test]
    fn boarding_is_refused_where_pickup_is_forbidden() {
        let now = at(DAY, 7, 50);
        let state = state(now, vec![]);
        let t = &state.timetable;
        let request = Request {
            from: Position { lat: 50.03, lon: 4.02 },
            to: Position { lat: 50.05, lon: 4.02 },
            time: now,
            arrive_by: false,
            max_walk_meters: 300,
        };
        let mut scratch = Scratch::new(t.stops.len(), t.patterns.len());
        assert!(plan(&state, &request, &mut scratch).is_empty());
    }

    /// Line 1 goes from O to M. From there one can walk to T, but only the bus
    /// of line 2, slower than the walk, allows a second walk from T.
    fn slow_connection() -> crate::gtfs::Timetable {
        let mut files = std::collections::HashMap::from(
            [
                ("routes.txt", "route_id,route_type\nR1,3\nR2,3\n"),
                (
                    "stops.txt",
                    "stop_id,stop_lat,stop_lon\nO,50.0,4.0\nM,50.0,4.02\nM2,50.0001,4.02\nT,50.0027,4.02\n",
                ),
                ("calendar_dates.txt", "service_id,date,exception_type\nall,20261223,1\n"),
                ("trips.txt", "trip_id,route_id,service_id\n1-A,R1,all\n2-A,R2,all\n"),
                (
                    "stop_times.txt",
                    "trip_id,stop_id,stop_sequence,arrival_time,departure_time\n\
                    1-A,O,1,08:00:00,08:00:00\n1-A,M,2,08:10:00,08:10:00\n\
                    2-A,M2,1,08:12:00,08:12:00\n2-A,T,2,08:20:00,08:20:00\n",
                ),
            ]
            .map(|(name, text)| (name, text.to_owned())),
        );
        crate::gtfs::build::build(&mut files).unwrap().0
    }

    #[test]
    fn a_stop_reached_sooner_on_foot_is_still_reached_by_bus() {
        let now = at(DAY, 7, 50);
        let mut engine = Engine::new(Arc::new(slow_connection()), Arc::default());
        let state = engine.refresh(now);
        let t = &state.timetable;
        let mut scratch = Scratch::new(t.stops.len(), t.patterns.len());
        for (arrive_by, time) in [(false, now), (true, at(DAY, 9, 0))] {
            let request = Request {
                from: Position { lat: 50.0, lon: 4.0 },
                to: Position { lat: 50.0055, lon: 4.02 },
                time,
                arrive_by,
                max_walk_meters: 500,
            };
            let results = plan(&state, &request, &mut scratch);
            assert_eq!(results.len(), 1, "arrive_by: {arrive_by}");
            assert_eq!(trips(&results[0]), ["1-A", "2-A"]);
            assert!(results[0].legs.windows(2).all(|w| w[0].arrival <= w[1].departure));
        }
    }

    /// Line 1 runs once, in the morning; line 2 runs again in the evening.
    fn sparse_connection() -> crate::gtfs::Timetable {
        let mut files = std::collections::HashMap::from(
            [
                ("routes.txt", "route_id,route_type\nR1,3\nR2,3\n"),
                ("stops.txt", "stop_id,stop_lat,stop_lon\nO,50.0,4.0\nM,50.0,4.02\nT,50.03,4.02\n"),
                (
                    "calendar_dates.txt",
                    "service_id,date,exception_type\nall,20261223,1\nbefore,20261222,1\n",
                ),
                (
                    "trips.txt",
                    "trip_id,route_id,service_id\n1-A,R1,all\n2-A,R2,all\n3-A,R2,all\n\
                    4-A,R1,all\n9-B,R1,before\n8-B,R2,before\n",
                ),
                (
                    "stop_times.txt",
                    "trip_id,stop_id,stop_sequence,arrival_time,departure_time\n\
                    1-A,O,1,08:00:00,08:00:00\n1-A,M,2,08:10:00,08:10:00\n\
                    2-A,M,1,08:20:00,08:20:00\n2-A,T,2,08:30:00,08:30:00\n\
                    3-A,M,1,19:00:00,19:00:00\n3-A,T,2,19:10:00,19:10:00\n\
                    4-A,O,1,03:00:00,03:00:00\n4-A,M,2,03:10:00,03:10:00\n\
                    9-B,O,1,15:00:00,15:00:00\n9-B,M,2,15:10:00,15:10:00\n\
                    8-B,M,1,15:20:00,15:20:00\n8-B,T,2,15:30:00,15:30:00\n",
                ),
            ]
            .map(|(name, text)| (name, text.to_owned())),
        );
        crate::gtfs::build::build(&mut files).unwrap().0
    }

    /// An hourly line with a change, on the days around both clock changes.
    #[test]
    fn arrive_by_is_tight_on_every_day_even_when_clocks_change() {
        let days = ["20261024", "20261025", "20261026", "20270115", "20270116", "20270327"]
            .into_iter()
            .chain(["20270328", "20270329"]);
        let calendar: String = days.clone().map(|d| format!("all,{d},1\n")).collect();
        let (mut trips_file, mut times) = (String::new(), String::new());
        for hour in 5..23 {
            trips_file += &format!("a{hour},R1,all\nb{hour},R2,all\n");
            times += &format!(
                "a{hour},O,1,{hour:02}:00:00,{hour:02}:00:00\na{hour},M,2,{hour:02}:10:00,{hour:02}:10:00\n\
                b{hour},M,1,{hour:02}:15:00,{hour:02}:15:00\nb{hour},T,2,{hour:02}:25:00,{hour:02}:25:00\n"
            );
        }
        let mut files = std::collections::HashMap::from([
            ("routes.txt", "route_id,route_type\nR1,3\nR2,3\n".to_owned()),
            (
                "stops.txt",
                "stop_id,stop_lat,stop_lon\nO,50.0,4.0\nM,50.0,4.02\nT,50.03,4.02\n".to_owned(),
            ),
            ("calendar_dates.txt", format!("service_id,date,exception_type\n{calendar}")),
            ("trips.txt", format!("trip_id,route_id,service_id\n{trips_file}")),
            (
                "stop_times.txt",
                format!("trip_id,stop_id,stop_sequence,arrival_time,departure_time\n{times}"),
            ),
        ]);
        let timetable = Arc::new(crate::gtfs::build::build(&mut files).unwrap().0);
        for name in days {
            let day = crate::time::parse_gtfs_date(name).unwrap();
            let state = Engine::new(timetable.clone(), Arc::default()).refresh(at(day, 4, 0));
            let mut scratch = Scratch::new(timetable.stops.len(), timetable.patterns.len());
            for minute in (6 * 60..24 * 60).step_by(25) {
                let deadline = at(day, 0, minute);
                let request = Request {
                    from: Position { lat: 50.0, lon: 4.0 },
                    to: Position { lat: 50.03, lon: 4.02 },
                    time: deadline,
                    arrive_by: true,
                    max_walk_meters: 500,
                };
                let results = plan(&state, &request, &mut scratch);
                // The last arrival at hh:25 that is not later.
                let expected = at(day, ((minute - 25) / 60).min(22), 25);
                assert_eq!(results.first().map(|r| r.arrival), Some(expected), "{name} {minute}");
                assert!(results.iter().all(|r| r.arrival <= deadline));
                assert!(results.iter().all(|r| deadline - r.arrival <= MAX_EARLY));
            }
        }
    }

    /// The latest last leg goes with a wait of ten hours: that journey is too
    /// long, but the same departure also arrives at 08:30.
    #[test]
    fn a_long_wait_does_not_hide_the_better_connection() {
        let mut engine = Engine::new(Arc::new(sparse_connection()), Arc::default());
        let state = engine.refresh(at(DAY, 1, 0));
        let t = &state.timetable;
        let mut scratch = Scratch::new(t.stops.len(), t.patterns.len());
        let mut ask = |time, arrive_by| {
            let request = Request {
                from: Position { lat: 50.0, lon: 4.0 },
                to: Position { lat: 50.03, lon: 4.02 },
                time,
                arrive_by,
                max_walk_meters: 500,
            };
            plan(&state, &request, &mut scratch)
        };
        let evening = ask(at(DAY, 20, 0), true);
        assert_eq!(trips(&evening[0]), ["1-A", "2-A"]);
        assert_eq!(evening[0].arrival, at(DAY, 8, 30));
        // The same in the other direction: leaving at 02:00, no need to take the
        // 03:00 bus and wait five hours at the change.
        let night = ask(at(DAY, 2, 0), false);
        assert_eq!(trips(&night[0]), ["1-A", "2-A"]);
        assert!(evening.iter().all(|i| i.arrival >= at(DAY, 8, 0)), "nothing from the day before");
    }

    /// The last bus of the evening ends in a night at the change: too long. The
    /// one before it is the answer.
    #[test]
    fn a_night_at_the_change_does_not_hide_the_evening() {
        let mut files = std::collections::HashMap::from(
            [
                ("routes.txt", "route_id,route_type\nR1,3\nR2,3\n"),
                ("stops.txt", "stop_id,stop_lat,stop_lon\nO,50.0,4.0\nM,50.0,4.02\nT,50.03,4.02\n"),
                ("calendar_dates.txt", "service_id,date,exception_type\nall,20261223,1\n"),
                (
                    "trips.txt",
                    "trip_id,route_id,service_id\n1-A,R1,all\n2-A,R2,all\n3-A,R1,all\n4-A,R2,all\n",
                ),
                (
                    "stop_times.txt",
                    "trip_id,stop_id,stop_sequence,arrival_time,departure_time\n\
                    1-A,O,1,21:00:00,21:00:00\n1-A,M,2,21:10:00,21:10:00\n\
                    2-A,M,1,21:20:00,21:20:00\n2-A,T,2,21:30:00,21:30:00\n\
                    3-A,O,1,23:00:00,23:00:00\n3-A,M,2,23:10:00,23:10:00\n\
                    4-A,M,1,30:30:00,30:30:00\n4-A,T,2,30:40:00,30:40:00\n",
                ),
            ]
            .map(|(name, text)| (name, text.to_owned())),
        );
        let timetable = crate::gtfs::build::build(&mut files).unwrap().0;
        let state = Engine::new(Arc::new(timetable), Arc::default()).refresh(at(DAY, 20, 0));
        let t = &state.timetable;
        let request = Request {
            from: Position { lat: 50.0, lon: 4.0 },
            to: Position { lat: 50.03, lon: 4.02 },
            time: at(DAY, 31, 0),
            arrive_by: true,
            max_walk_meters: 500,
        };
        let found = plan(&state, &request, &mut Scratch::new(t.stops.len(), t.patterns.len()));
        assert_eq!(found.iter().map(trips).collect::<Vec<_>>(), [["1-A", "2-A"]]);
    }

    #[test]
    fn a_bus_predicted_at_a_stop_can_still_be_taken_there() {
        // At 07:59 the operator already predicts the 08:00 departure, on time.
        let now = at(DAY, 7, 59);
        let state = state(now, vec![update("1-A", false, Some((1, 0, at(DAY, 8, 0))))]);
        assert_eq!(trips(&ask(&state, at(DAY, 7, 50), false)[0]), ["1-A", "3-A"]);
    }

    #[test]
    fn a_bus_never_arrives_before_it_leaves() {
        // Not begun, yet predicted 29 min early further on.
        let now = at(DAY, 7, 45);
        let state = state(now, vec![update("1-A", false, Some((3, -1_740, at(DAY, 7, 50))))]);
        let found = ask(&state, at(DAY, 7, 50), false);
        assert_eq!(trips(&found[0]), ["1-A", "3-A"]);
        for leg in found.iter().flat_map(|i| &i.legs) {
            assert!(leg.departure <= leg.arrival);
        }
    }
}
