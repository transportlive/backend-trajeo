//! Follows each bus from one measured position to the next, and tells how long it
//! took along each section.
//!
//! Two positions are 13 to 33 s apart. What they can tell:
//! - a bus that stands within reach of a stop is left out: it takes riders, waits
//!   for its time, or its driver has a break. A queue that ends at a stop is left
//!   out with it;
//! - a stop made between two positions cannot be told from slow driving. It costs
//!   about 5 s in the recordings, on the usual days as well;
//! - neither can a red light: it stands on the usual days too, and three trips
//!   rarely all meet it.

use std::collections::HashMap;

use super::model::Pass;
use super::sections::{Sections, Span};
use crate::core::geo::{Point5, Track};
use crate::core::time::Day;
use crate::timetable::Timetable;
use crate::timetable::model::Pattern;

/// A bus farther from its line is on a diversion, or on another trip.
const OFF_LINE_METERS: f64 = 35.0;
/// Below this between two positions, a bus stands still: the GPS moves by itself.
const STILL_METERS: f64 = 15.0;
const AT_STOP_METERS: f64 = 40.0;
/// Around the first and the last stop, buses wait and turn.
const END_METERS: f64 = 80.0;
/// Without news for longer, what happened between two positions is unknown.
const GAP_SECONDS: i64 = 90;
const FASTEST: f64 = 30.0;
/// Part of a section that a trip must cover to speak of it.
const LEAST_SHARE: f64 = 0.5;
/// Forgets a bus without a new position.
const FORGET_SECONDS: i64 = 300;
/// The times of the timetable are whole minutes: they are read over at least this
/// many of them.
const PLAN_SECONDS: u32 = 360;

/// A measured position of a trip.
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub trip: u32,
    pub day: Day,
    pub point: Point5,
    /// First stop not yet passed.
    pub next: u32,
    pub time: i64,
}

struct Follower {
    along: f64,
    time: i64,
    /// Section on which time is being counted, by its place among those of the shape.
    span: usize,
    seconds: f64,
    meters: f64,
}

#[derive(Default)]
pub struct Followers(HashMap<(u32, Day), Follower>);

/// Where a bus is along its line, unless it is away from it.
fn place(t: &Timetable, pattern: &Pattern, reading: &Reading) -> Option<f64> {
    let last = pattern.stop_count.checked_sub(1)?;
    // The window tells apart the two directions of a street used twice.
    let from = t.along(pattern, reading.next.saturating_sub(1).min(last)) - AT_STOP_METERS;
    let to = t.along(pattern, reading.next.min(last)) + AT_STOP_METERS;
    let track = Track::new(&t.shape(pattern.shape));
    let found = track.project(reading.point, from.max(0.0), to)?;
    let is_inside = found.along > t.along(pattern, 0) + END_METERS
        && found.along < t.along(pattern, last) - END_METERS;
    (found.offset <= OFF_LINE_METERS && is_inside).then_some(found.along)
}

fn is_at_stop(t: &Timetable, pattern: &Pattern, along: f64) -> bool {
    let next = (0..pattern.stop_count).find(|&p| t.along(pattern, p) >= along - AT_STOP_METERS);
    next.is_some_and(|p| t.along(pattern, p) <= along + AT_STOP_METERS)
}

/// Seconds for one metre in the timetable, around a part of the line.
fn planned(t: &Timetable, trip: u32, span: &Span) -> f32 {
    let pattern = t.pattern_of(trip);
    let last = pattern.stop_count - 1;
    let along = |p| t.along(pattern, p);
    let mut from = (0..=last).rev().find(|&p| along(p) <= span.start()).unwrap_or(0);
    let mut to = (0..=last).find(|&p| along(p) >= span.end()).unwrap_or(last);
    let seconds = |from, to| t.arrival(trip, to).saturating_sub(t.departure(trip, from));
    while seconds(from, to) < PLAN_SECONDS && (from > 0 || to < last) {
        from = from.saturating_sub(1);
        to = (to + 1).min(last);
    }
    (f64::from(seconds(from, to)) / (along(to) - along(from)).max(1.0)) as f32
}

/// The same trip number on two days is two trips.
fn name(trip: u32, day: Day) -> u32 {
    trip ^ (day as u32).rotate_left(25)
}

impl Follower {
    fn new(along: f64, time: i64, spans: &[Span]) -> Self {
        let span = spans.partition_point(|s| s.end() <= along);
        Self { along, time, span, seconds: 0.0, meters: 0.0 }
    }

    /// Shares the time since the last position among the sections crossed.
    fn advance(&mut self, spans: &[Span], along: f64, time: i64, mut left: impl FnMut(&Span, f64)) {
        let (from, spent) = (self.along, (time - self.time) as f64);
        let meters = (along - from).max(0.0);
        while let Some(span) = spans.get(self.span) {
            if meters < 1.0 {
                if from >= span.start() {
                    self.seconds += spent;
                }
                break;
            }
            let crossed = along.min(span.end()) - from.max(span.start());
            if crossed > 0.0 {
                self.seconds += spent * crossed / meters;
                self.meters += crossed;
            }
            if along < span.end() {
                break;
            }
            if self.meters >= (span.end() - span.start()) * LEAST_SHARE {
                left(span, self.seconds / self.meters);
            }
            self.span += 1;
            (self.seconds, self.meters) = (0.0, 0.0);
        }
        self.along = self.along.max(along);
        self.time = time;
    }
}

impl Followers {
    /// Takes in new positions; gives the sections that were left.
    pub fn read(
        &mut self,
        t: &Timetable,
        sections: &Sections,
        readings: impl Iterator<Item = Reading>,
        mut found: impl FnMut(Pass),
    ) {
        for reading in readings {
            let key = (reading.trip, reading.day);
            if self.0.get(&key).is_some_and(|f| f.time >= reading.time) {
                continue;
            }
            let pattern = t.pattern_of(reading.trip);
            let spans = sections.along(pattern.shape);
            if spans.is_empty() {
                continue;
            }
            let Some(along) = place(t, pattern, &reading) else {
                self.0.remove(&key);
                continue;
            };
            let new = Follower::new(along, reading.time, spans);
            let follower = self.0.entry(key).or_insert(new);
            let (spent, moved) = (reading.time - follower.time, along - follower.along);
            let is_credible = spent <= GAP_SECONDS
                && moved >= -AT_STOP_METERS
                && moved <= FASTEST * (spent as f64) + AT_STOP_METERS;
            if !is_credible {
                *follower = Follower::new(along, reading.time, spans);
                continue;
            }
            if moved < STILL_METERS && is_at_stop(t, pattern, along) {
                // The place does not change either: the next move counts whole.
                follower.time = reading.time;
                continue;
            }
            follower.advance(spans, along, reading.time, |span, pace| {
                found(Pass {
                    section: span.section,
                    trip: name(reading.trip, reading.day),
                    time: reading.time,
                    pace: pace as f32,
                    planned: planned(t, reading.trip, span),
                });
            });
        }
    }

    /// The buses that are still on a section, as if each left it now: they took at
    /// least this long. Shows a queue before anyone came out of it.
    pub fn waiting(
        &self,
        t: &Timetable,
        sections: &Sections,
        now: i64,
        mut found: impl FnMut(Pass),
    ) {
        for ((trip, day), follower) in &self.0 {
            if now - follower.time > GAP_SECONDS || follower.seconds < 60.0 {
                continue;
            }
            let spans = sections.along(t.pattern_of(*trip).shape);
            let Some(span) = spans.get(follower.span) else { continue };
            found(Pass {
                section: span.section,
                trip: name(*trip, *day),
                time: follower.time,
                pace: (follower.seconds / (span.end() - span.start())) as f32,
                planned: planned(t, *trip, span),
            });
        }
    }

    pub fn forget(&mut self, now: i64) {
        self.0.retain(|_, f| (0..=FORGET_SECONDS).contains(&(now - f.time)));
        if self.0.capacity() > 4 * self.0.len() + 64 {
            self.0.shrink_to_fit();
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Bytes held in memory.
    pub fn memory(&self) -> usize {
        self.0.capacity() * (size_of::<((u32, Day), Follower)>() + 1)
    }
}
