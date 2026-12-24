//! RAPTOR over the compact timetable, with delays and cancellations.
//!
//! One implementation serves both directions. An "arrive by" search is the same
//! search on a mirrored clock: times change sign, stops are read backwards, and
//! boarding and alighting swap roles. Inside the search, a smaller time is
//! always better.

use std::sync::Arc;

use super::margins::Margins;
use super::scratch::{EMPTY, Label, Scratch, UNREACHED};
use crate::core::geo::distance;
use crate::core::time::{Day, service_origin};
use crate::modules::vehicles::eta::delay_at;
use crate::modules::vehicles::model::{LiveState, TripState};
use crate::timetable::Timetable;
use crate::timetable::days::DayTrips;
use crate::timetable::model::{NO_DROP_OFF, NO_PICKUP, NONE, TRAIN, kind_bit};

/// Margin to change, on top of the walk.
const CHANGE_SECONDS: i32 = 60;
/// The same when a train is involved: stairs, long platforms, doors that close
/// before the departure.
const TRAIN_CHANGE_SECONDS: i32 = 240;
/// 4.5 km/h.
const WALK_METERS_PER_SECOND: f64 = 1.25;
/// No vehicle goes from one stop to another faster than this, as the crow flies.
const FASTEST_METERS_PER_SECOND: f64 = 70.0;
/// The timetables are rounded to the minute: a short hop may take no time at all.
const ROUNDING_SECONDS: i32 = 180;

/// Margin between a ride that ends or starts at `stop` and another one at `to`,
/// the walk not included. A stop tells which vehicles serve it, so it is enough
/// to know the kind of one ride.
pub fn change_seconds(t: &Timetable, kind: u8, stop: u32, to: u32) -> i32 {
    let (a, b) = (&t.stops[stop as usize], &t.stops[to as usize]);
    let same_station = stop == to || a.parent != NONE && a.parent == b.parent;
    if same_station && b.change > 0 {
        return i32::from(b.change);
    }
    if (kind | b.kinds) & TRAIN != 0 { TRAIN_CHANGE_SECONDS } else { CHANGE_SECONDS }
}

pub fn walk_seconds(meters: u32) -> i32 {
    (f64::from(meters) / WALK_METERS_PER_SECOND).ceil() as i32
}

/// A trip on a service day with its delay resolved once.
#[derive(Clone, Copy)]
struct Run<'a> {
    trip: u32,
    day_slot: u8,
    offset: i32,
    /// Delay of the vehicle on the map.
    delay: i32,
    /// What the operator says about this trip.
    said: Option<&'a TripState>,
    /// Use its delays: there is no such vehicle.
    is_announced: bool,
    /// Not departed yet: an advance means nothing.
    waiting: bool,
    /// Stops before this one are already behind the bus.
    first_open: u32,
}

/// Ride of a result, in travel order and Unix time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ride {
    pub trip: u32,
    pub day: Day,
    pub board: u32,
    pub alight: u32,
    pub departure: i64,
    pub arrival: i64,
}

pub struct Query<'a> {
    pub state: &'a LiveState,
    /// Unix time: earliest departure, or latest arrival with `arrive_by`.
    pub time: i64,
    pub arrive_by: bool,
    /// Stops near the origin and the destination, with walking metres.
    pub origins: &'a [(u32, u32)],
    pub destinations: &'a [(u32, u32)],
    /// Journeys that end later, or begin sooner with `arrive_by`, are of no use.
    pub limit: Option<i64>,
    /// For each route, whether it may be used. `None` = all.
    pub allowed: Option<&'a [bool]>,
    /// Exact ends of the journey, latitude and longitude.
    pub from: (f64, f64),
    pub to: (f64, f64),
}

struct Search<'a, const REVERSE: bool> {
    state: &'a LiveState,
    base: i64,
    /// Service days, with their origin after `base`.
    days: Vec<(Day, i32, Arc<DayTrips>)>,
    margins: Margins,
}

impl<'a, const REVERSE: bool> Search<'a, REVERSE> {
    fn sign(time: i32) -> i32 {
        if REVERSE { -time } else { time }
    }

    /// Resolves realtime information. `None` when the trip cannot be used.
    fn run(&self, trip: u32, slot: usize) -> Option<Run<'a>> {
        let (day, offset, _) = self.days[slot];
        let mut run = Run {
            trip,
            day_slot: slot as u8,
            offset,
            delay: 0,
            said: None,
            is_announced: false,
            waiting: false,
            first_open: 0,
        };
        let vehicle = self.state.vehicle_of(trip, day);
        if let Some(vehicle) = vehicle {
            run.delay = vehicle.delay.unwrap_or(0);
            run.first_open = vehicle.next;
        }
        if let Some(state) = self.state.trip_state(trip, day) {
            if state.cancelled {
                return None;
            }
            run.said = Some(state);
            if vehicle.is_none() && self.state.is_recent(trip, state) {
                run.is_announced = true;
                run.waiting = self.state.is_waiting(trip, day, state);
                run.first_open = state.first_open(self.state.reference(trip));
            }
        }
        Some(run)
    }

    fn usable(&self, run: &Run, position: u32, forbidden: u8) -> bool {
        let t = &self.state.timetable;
        let rules = t.pattern_rules[(t.pattern_of(run.trip).first_stop + position) as usize];
        rules & forbidden == 0
            && position >= run.first_open
            && run.said.is_none_or(|s| s.skipped.binary_search(&position).is_err())
    }

    fn delay(run: &Run, position: u32) -> i32 {
        let delay = match run.said.filter(|_| run.is_announced) {
            Some(state) => {
                let delay = state.delay_at(position).unwrap_or(0);
                if run.waiting { delay.max(0) } else { delay }
            }
            _ => run.delay,
        };
        delay_at(position, delay)
    }

    fn departure(&self, run: &Run, position: u32) -> i32 {
        run.offset
            + self.state.timetable.departure(run.trip, position) as i32
            + Self::delay(run, position)
    }

    fn arrival(&self, run: &Run, position: u32) -> i32 {
        run.offset
            + self.state.timetable.arrival(run.trip, position) as i32
            + Self::delay(run, position)
    }

    /// Mirrored time at which the search gets on the bus.
    fn enter(&self, run: &Run, position: u32) -> i32 {
        Self::sign(if REVERSE {
            self.arrival(run, position)
        } else {
            self.departure(run, position)
        })
    }

    fn exit(&self, run: &Run, position: u32) -> i32 {
        Self::sign(if REVERSE {
            self.departure(run, position)
        } else {
            self.arrival(run, position)
        })
    }

    /// First bus of a pattern that can be taken from `ready`.
    fn catch(&self, pattern: u32, position: u32, ready: i32) -> Option<(Run<'a>, i32)> {
        let t = &self.state.timetable;
        // No trip of this line is later or earlier than these.
        let (late, early) = self.margins.of(pattern);
        let mut best: Option<(Run, i32)> = None;
        for slot in 0..self.days.len() {
            let (_, offset, trips) = &self.days[slot];
            let offset = *offset;
            // The trips are sorted by their start, and none lasts longer than
            // `longest`: only a few of them can be the right one.
            let (longest, trips) = (trips.longest(pattern), trips.of(pattern));
            let start = |trip: u32| offset + t.trips[trip as usize].start as i32;
            let (first, last) = if REVERSE {
                (0, trips.partition_point(|&i| start(i) <= early.saturating_sub(ready)))
            } else {
                let from = ready.saturating_sub(late + longest);
                (trips.partition_point(|&i| start(i) < from), trips.len())
            };
            for step in 0..last - first {
                let trip = trips[if REVERSE { last - 1 - step } else { first + step }];
                let soonest =
                    if REVERSE { -(start(trip) + longest) - late } else { start(trip) - early };
                if best.is_some_and(|(_, time)| soonest >= time) {
                    break;
                }
                // Cheap test on the timetable before looking at realtime data.
                let planned =
                    if REVERSE { t.arrival(trip, position) } else { t.departure(trip, position) };
                let planned = Self::sign(offset + planned as i32);
                let (sooner, later) = if REVERSE { (late, early) } else { (early, late) };
                if planned + later < ready || best.is_some_and(|(_, time)| planned - sooner >= time)
                {
                    continue;
                }
                let Some(run) = self.run(trip, slot) else { continue };
                let time = self.enter(&run, position);
                let forbidden = if REVERSE { NO_DROP_OFF } else { NO_PICKUP };
                if time >= ready
                    && best.is_none_or(|(_, b)| time < b)
                    && self.usable(&run, position, forbidden)
                {
                    best = Some((run, time));
                }
            }
        }
        best
    }

    fn solve(&self, query: &Query, scratch: &mut Scratch) -> Vec<Vec<Ride>> {
        let t = &self.state.timetable;
        scratch.reset();
        let (sources, targets) = if REVERSE {
            (query.destinations, query.origins)
        } else {
            (query.origins, query.destinations)
        };
        let start = Self::sign((query.time - self.base) as i32);
        for &(stop, meters) in targets {
            scratch.egress[stop as usize] = walk_seconds(meters);
            scratch.egress_stops.push(stop);
        }
        for &(stop, meters) in sources {
            let time = start + walk_seconds(meters);
            scratch.rounds[0][stop as usize] = Label { time, ..EMPTY };
            scratch.touched[0].push(stop);
            scratch.best[stop as usize] = time;
            if !std::mem::replace(&mut scratch.is_marked[stop as usize], true) {
                scratch.marked.push(stop);
            }
        }

        // The search goes towards this point: what is too far from it to improve
        // the best arrival is left aside.
        let end = if REVERSE { query.from } else { query.to };
        let at_best = |stop: u32| {
            let stop = &t.stops[stop as usize];
            let meters = distance(stop.lat(), stop.lon(), end.0, end.1);
            ((meters / FASTEST_METERS_PER_SECOND) as i32 - ROUNDING_SECONDS).max(0)
        };
        let limit = query.limit.map(|limit| Self::sign((limit - self.base) as i32));
        let mut target = limit.map_or(UNREACHED, |limit| limit + 1);
        let mut results = Vec::new();
        for round in 1..=super::scratch::MAX_ROUNDS {
            // Patterns to scan, from the first stop reached in the last round.
            scratch.queue.clear();
            for &stop in &scratch.marked {
                for usage in t.stop_uses(stop) {
                    let route = t.patterns[usage.pattern as usize].route as usize;
                    if query.allowed.is_some_and(|allowed| !allowed[route]) {
                        continue;
                    }
                    let slot = &mut scratch.queued[usage.pattern as usize];
                    if *slot == NONE {
                        scratch.queue.push(usage.pattern);
                        *slot = usage.position;
                    } else if REVERSE {
                        *slot = (*slot).max(usage.position);
                    } else {
                        *slot = (*slot).min(usage.position);
                    }
                }
            }
            let (before, after) = scratch.rounds.split_at_mut(round);
            let (previous, current) = (&before[round - 1], &mut after[0]);
            let mut improved: Vec<u32> = Vec::new();
            let mut goal = None;
            for &index in &scratch.queue {
                let from = std::mem::replace(&mut scratch.queued[index as usize], NONE);
                let pattern = &t.patterns[index as usize];
                let count = pattern.stop_count;
                let kind = kind_bit(t.routes[pattern.route as usize].kind);
                let mut riding: Option<(Run, u32)> = None;
                let steps = if REVERSE { from + 1 } else { count - from };
                for step in 0..steps {
                    let position = if REVERSE { from - step } else { from + step };
                    let stop = t.stop_at(pattern, position) as usize;
                    if let Some((run, board)) = &riding {
                        let time = self.exit(run, position);
                        let forbidden = if REVERSE { NO_PICKUP } else { NO_DROP_OFF };
                        if time < scratch.best_ride[stop].min(target)
                            && (target == UNREACHED || time + at_best(stop as u32) < target)
                            && self.usable(run, position, forbidden)
                        {
                            let label = &mut current[stop];
                            if label.time == UNREACHED {
                                scratch.touched[round].push(stop as u32);
                            }
                            let ready = time + change_seconds(t, kind, stop as u32, stop as u32);
                            *label = Label {
                                time: ready,
                                ride_time: time,
                                trip: run.trip,
                                walk_from: NONE,
                                board: *board as u16,
                                alight: position as u16,
                                day: run.day_slot,
                            };
                            scratch.best_ride[stop] = time;
                            scratch.best[stop] = scratch.best[stop].min(ready);
                            improved.push(stop as u32);
                            let egress = scratch.egress[stop];
                            if egress != UNREACHED && time + egress < target {
                                target = time + egress;
                                goal = Some(stop as u32);
                            }
                        }
                    }
                    if scratch.is_marked[stop] {
                        let ready = previous[stop].time;
                        let worth = riding
                            .as_ref()
                            .is_none_or(|(run, _)| ready < self.enter(run, position));
                        if worth
                            && let Some((run, time)) = self.catch(index, position, ready)
                            && riding
                                .as_ref()
                                .is_none_or(|(old, _)| time < self.enter(old, position))
                        {
                            riding = Some((run, position));
                        }
                    }
                }
            }
            for stop in scratch.marked.drain(..) {
                scratch.is_marked[stop as usize] = false;
            }
            improved.sort_unstable();
            improved.dedup();

            if let Some(stop) = goal {
                results.push((round, stop));
            }
            // Walks to other stops.
            for &stop in &improved {
                let Label { ride_time, trip, .. } = current[stop as usize];
                let kind = kind_bit(t.route_of(trip).kind);
                for link in t.stop_transfers(stop) {
                    let margin = change_seconds(t, kind, stop, link.to);
                    let time = ride_time + walk_seconds(link.meters) + margin;
                    let to = link.to as usize;
                    if time < scratch.best[to].min(target)
                        && (target == UNREACHED || time + at_best(link.to) < target)
                    {
                        let label = &mut current[to];
                        if label.time == UNREACHED {
                            scratch.touched[round].push(link.to);
                        }
                        label.time = time;
                        label.walk_from = stop;
                        scratch.best[to] = time;
                        if !std::mem::replace(&mut scratch.is_marked[to], true) {
                            scratch.marked.push(link.to);
                        }
                    }
                }
                if !std::mem::replace(&mut scratch.is_marked[stop as usize], true) {
                    scratch.marked.push(stop);
                }
            }
            if scratch.marked.is_empty() {
                break;
            }
        }
        results.into_iter().map(|(round, stop)| self.trace(scratch, round, stop)).collect()
    }

    fn trace(&self, scratch: &Scratch, round: usize, mut stop: u32) -> Vec<Ride> {
        let t = &self.state.timetable;
        let mut rides = Vec::with_capacity(round);
        for round in (1..=round).rev() {
            let mut label = scratch.rounds[round][stop as usize];
            // The last leg always ends by bus; the others may end with a walk.
            if !rides.is_empty() && label.walk_from != NONE {
                label = scratch.rounds[round][label.walk_from as usize];
            }
            let slot = usize::from(label.day);
            let Some(run) = self.run(label.trip, slot) else { return Vec::new() };
            let (enter, exit) = (u32::from(label.board), u32::from(label.alight));
            let (board, alight) = if REVERSE { (exit, enter) } else { (enter, exit) };
            rides.push(Ride {
                trip: label.trip,
                day: self.days[slot].0,
                board,
                alight,
                departure: self.base + i64::from(self.departure(&run, board)),
                arrival: self.base + i64::from(self.arrival(&run, alight)),
            });
            stop = t.stop_at(t.pattern_of(label.trip), enter);
        }
        if !REVERSE {
            rides.reverse();
        }
        rides
    }
}

/// Best journeys for each number of changes; each one is a list of rides.
pub fn solve(query: &Query, scratch: &mut Scratch) -> Vec<Vec<Ride>> {
    let day = crate::core::time::local_day(query.time);
    let state = query.state;
    let base = service_origin(day);
    let days = [day - 1, day, day + 1]
        .into_iter()
        .map(|d| (d, (service_origin(d) - base) as i32, state.days.get(&state.timetable, d)))
        .filter(|(_, _, trips)| !trips.is_empty())
        .collect();
    let margins = Margins::of_state(state);
    if query.arrive_by {
        Search::<true> { state, base, days, margins }.solve(query, scratch)
    } else {
        Search::<false> { state, base, days, margins }.solve(query, scratch)
    }
}
