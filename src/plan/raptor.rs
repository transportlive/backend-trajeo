//! RAPTOR over the compact timetable, with delays and cancellations.
//!
//! One implementation serves both directions. An "arrive by" search is the same
//! search on a mirrored clock: times change sign, stops are read backwards, and
//! boarding and alighting swap roles. Inside the search, a smaller time is
//! always better.

use std::sync::Arc;

use crate::gtfs::days::DayTrips;
use crate::gtfs::model::{NO_DROP_OFF, NO_PICKUP, NONE};
use crate::live::engine::LiveState;
use crate::live::eta::delay_at;
use crate::time::{Day, service_origin};

/// Bus legs at most, so four changes.
pub const MAX_ROUNDS: usize = 5;
/// Margin to change buses, on top of the walk.
const CHANGE_SECONDS: i32 = 60;
/// 4.5 km/h.
const WALK_METERS_PER_SECOND: f64 = 1.25;
const UNREACHED: i32 = i32::MAX;
const MAX_LATE: i32 = 10_800;
const MAX_EARLY: i32 = 1_800;

pub fn walk_seconds(meters: u32) -> i32 {
    (f64::from(meters) / WALK_METERS_PER_SECOND).ceil() as i32
}

#[derive(Clone, Copy)]
struct Label {
    /// Best time at the stop in this round, by bus or after a walk.
    time: i32,
    /// Best time when stepping off a bus in this round.
    ride_time: i32,
    trip: u32,
    /// Stop reached by bus from which one walks here, or `NONE`.
    walk_from: u32,
    board: u16,
    alight: u16,
    day: u8,
}

const EMPTY: Label = Label {
    time: UNREACHED,
    ride_time: UNREACHED,
    trip: NONE,
    walk_from: NONE,
    board: 0,
    alight: 0,
    day: 0,
};

/// Buffers reused between searches.
pub struct Scratch {
    rounds: Vec<Vec<Label>>,
    touched: Vec<Vec<u32>>,
    /// Best time at each stop, by any means.
    best: Vec<i32>,
    /// Best time when stepping off a bus. Kept apart: only these arrivals may be
    /// followed by a walk, even where one can walk to the stop sooner.
    best_ride: Vec<i32>,
    egress: Vec<i32>,
    egress_stops: Vec<u32>,
    marked: Vec<u32>,
    is_marked: Vec<bool>,
    queue: Vec<u32>,
    queued: Vec<u32>,
}

impl Scratch {
    pub fn new(stops: usize, patterns: usize) -> Self {
        Self {
            rounds: vec![vec![EMPTY; stops]; MAX_ROUNDS + 1],
            touched: vec![Vec::new(); MAX_ROUNDS + 1],
            best: vec![UNREACHED; stops],
            best_ride: vec![UNREACHED; stops],
            egress: vec![UNREACHED; stops],
            egress_stops: Vec::new(),
            marked: Vec::new(),
            is_marked: vec![false; stops],
            queue: Vec::new(),
            queued: vec![NONE; patterns],
        }
    }

    pub fn fits(&self, stops: usize, patterns: usize) -> bool {
        self.best.len() == stops && self.queued.len() == patterns
    }

    fn reset(&mut self) {
        for (labels, touched) in self.rounds.iter_mut().zip(&mut self.touched) {
            for stop in touched.drain(..) {
                labels[stop as usize] = EMPTY;
                self.best[stop as usize] = UNREACHED;
                self.best_ride[stop as usize] = UNREACHED;
            }
        }
        for stop in self.egress_stops.drain(..) {
            self.egress[stop as usize] = UNREACHED;
        }
        for stop in self.marked.drain(..) {
            self.is_marked[stop as usize] = false;
        }
    }
}

/// A trip on a service day with its delay resolved once.
#[derive(Clone, Copy)]
struct Run {
    trip: u32,
    day_slot: u8,
    offset: i32,
    delay: i32,
    /// Stops before this one are already behind the bus.
    first_open: u32,
}

/// Bus leg of a result, in travel order and Unix time.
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
}

struct Search<'a, const REVERSE: bool> {
    state: &'a LiveState,
    base: i64,
    days: Vec<(Day, Arc<DayTrips>)>,
}

impl<const REVERSE: bool> Search<'_, REVERSE> {
    fn sign(time: i32) -> i32 {
        if REVERSE { -time } else { time }
    }

    /// Resolves realtime information. `None` when the trip cannot be used.
    fn run(&self, trip: u32, slot: usize) -> Option<Run> {
        let day = self.days[slot].0;
        let mut run = Run {
            trip,
            day_slot: slot as u8,
            offset: (service_origin(day) - self.base) as i32,
            delay: 0,
            first_open: 0,
        };
        if let Some(vehicle) = self.state.vehicle_of(trip, day) {
            run.delay = vehicle.delay.unwrap_or(0);
            run.first_open = vehicle.next;
        }
        if let Some(state) = self.state.trip_state(trip, day) {
            if state.cancelled {
                return None;
            }
            if let Some(known) = state.known
                && self.state.vehicle_of(trip, day).is_none()
                && let Some(delay) = self.state.untracked_delay(trip, day, state, known)
            {
                run.delay = delay;
                run.first_open = state.first_open(self.state.feed_time);
            }
        }
        Some(run)
    }

    fn usable(&self, run: &Run, position: u32, forbidden: u8) -> bool {
        let t = &self.state.timetable;
        let rules = t.pattern_rules[(t.pattern_of(run.trip).first_stop + position) as usize];
        rules & forbidden == 0
            && position >= run.first_open
            && !self.state.is_skipped(run.trip, self.days[usize::from(run.day_slot)].0, position)
    }

    fn departure(&self, run: &Run, position: u32) -> i32 {
        run.offset
            + self.state.timetable.departure(run.trip, position) as i32
            + delay_at(position, run.delay)
    }

    fn arrival(&self, run: &Run, position: u32) -> i32 {
        run.offset
            + self.state.timetable.arrival(run.trip, position) as i32
            + delay_at(position, run.delay)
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
    fn catch(&self, pattern: u32, position: u32, ready: i32) -> Option<(Run, i32)> {
        let t = &self.state.timetable;
        let mut best: Option<(Run, i32)> = None;
        for slot in 0..self.days.len() {
            let (day, trips) = &self.days[slot];
            let offset = (service_origin(*day) - self.base) as i32;
            for &trip in trips.of(pattern) {
                // Cheap test on the timetable before looking at realtime data.
                let planned =
                    if REVERSE { t.arrival(trip, position) } else { t.departure(trip, position) };
                let planned = Self::sign(offset + planned as i32);
                let (sooner, later) =
                    if REVERSE { (MAX_LATE, MAX_EARLY) } else { (MAX_EARLY, MAX_LATE) };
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

        let mut target = UNREACHED;
        let mut results = Vec::new();
        for round in 1..=MAX_ROUNDS {
            // Patterns to scan, from the first stop reached in the last round.
            scratch.queue.clear();
            for &stop in &scratch.marked {
                for usage in t.stop_uses(stop) {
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
            for &index in &scratch.queue {
                let from = std::mem::replace(&mut scratch.queued[index as usize], NONE);
                let pattern = &t.patterns[index as usize];
                let count = pattern.stop_count;
                let mut riding: Option<(Run, u32)> = None;
                let steps = if REVERSE { from + 1 } else { count - from };
                for step in 0..steps {
                    let position = if REVERSE { from - step } else { from + step };
                    let stop = t.stop_at(pattern, position) as usize;
                    if let Some((run, board)) = &riding {
                        let time = self.exit(run, position);
                        let forbidden = if REVERSE { NO_PICKUP } else { NO_DROP_OFF };
                        if time < scratch.best_ride[stop].min(target)
                            && self.usable(run, position, forbidden)
                        {
                            let label = &mut current[stop];
                            if label.time == UNREACHED {
                                scratch.touched[round].push(stop as u32);
                            }
                            *label = Label {
                                time,
                                ride_time: time,
                                trip: run.trip,
                                walk_from: NONE,
                                board: *board as u16,
                                alight: position as u16,
                                day: run.day_slot,
                            };
                            scratch.best_ride[stop] = time;
                            scratch.best[stop] = scratch.best[stop].min(time);
                            improved.push(stop as u32);
                        }
                    }
                    if scratch.is_marked[stop] {
                        let margin = if round > 1 { CHANGE_SECONDS } else { 0 };
                        let ready = previous[stop].time.saturating_add(margin);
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

            // Arrival at the target, then walks to other stops.
            let mut goal = None;
            for &stop in &improved {
                let egress = scratch.egress[stop as usize];
                if egress != UNREACHED {
                    let time = current[stop as usize].ride_time + egress;
                    if time < target {
                        target = time;
                        goal = Some(stop);
                    }
                }
            }
            if let Some(stop) = goal {
                results.push((round, stop));
            }
            for &stop in &improved {
                let ride_time = current[stop as usize].ride_time;
                for link in t.stop_transfers(stop) {
                    let time = ride_time + walk_seconds(link.meters);
                    let to = link.to as usize;
                    if time < scratch.best[to].min(target) {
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

/// Best journeys for each number of changes; each one is a list of bus legs.
pub fn solve(query: &Query, scratch: &mut Scratch) -> Vec<Vec<Ride>> {
    let day = crate::time::local_day(query.time);
    let state = query.state;
    let days = [day - 1, day, day + 1]
        .into_iter()
        .map(|d| (d, state.days.get(&state.timetable, d)))
        .filter(|(_, trips)| !trips.is_empty())
        .collect();
    let base = service_origin(day);
    if query.arrive_by {
        Search::<true> { state, base, days }.solve(query, scratch)
    } else {
        Search::<false> { state, base, days }.solve(query, scratch)
    }
}
