//! Follows one trip along its planned line, and notes when it leaves it.
//!
//! The limits come from the recordings of 2026-12-24 (5,952 positions of 826 trips
//! in service, away from the ends of their line): half are within 3 m of the
//! shape, 95 % within 10 m, 97 % within 43 m. Between 30 and 60 m there are 0.7 %
//! of them, mostly corners and wide junctions. Beyond, vehicles are elsewhere.

use super::super::model::Fix;
use super::geometry::{gap, turn};
use crate::core::geo::{Point5, Track};

/// On the planned line.
pub const NEAR: f64 = 30.0;
/// Away from it. In between nothing is concluded.
pub const FAR: f64 = 60.0;
/// A heading this different belongs to another road.
const MAX_TURN: u16 = 70;
/// Faster than any bus, metres a second.
const TOP_SPEED: f64 = 33.0;
/// Without news for so long, what happened in between is not known.
const LOST_AFTER: i64 = 180;
/// Longer than this away from its line, a vehicle does something else.
const MAX_ABSENCE: i64 = 2_700;
/// Points kept of one absence: 40 minutes at one every 30 s.
pub const MAX_POINTS: usize = 80;
/// Metres of line looked at together.
const PIECE: f64 = 150.0;
/// Two points closer than this are the same: a stop, or a red light.
const SPACING: f64 = 20.0;
/// Progress that confirms that the vehicle is back.
const PROGRESS: f64 = 20.0;

#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub along: f64,
    pub point: Point5,
    pub time: i64,
}

/// A trip away from its line.
#[derive(Clone, Debug)]
pub struct Absence {
    /// Last place on the line.
    pub exit: Place,
    pub points: Vec<Point5>,
    /// First place back on the line; `None` = not back yet.
    pub back: Option<Place>,
    pub last: i64,
}

#[derive(Debug)]
pub enum Event {
    /// On the line, and known to be driving along it.
    Normal(Place),
    /// Still away.
    Away(Absence),
    /// Back again.
    Returned(Absence),
}

#[derive(Default)]
pub struct Walker {
    pub last_time: i64,
    on: Option<Place>,
    points: Vec<Point5>,
    back: Option<Place>,
}

impl Walker {
    fn restart(&mut self, on: Option<Place>) {
        *self = Self { last_time: self.last_time, on, ..Self::default() };
    }

    /// The first place on the line between two distances: near enough, and in its
    /// direction. Piece by piece, because a line may use a road both ways.
    fn on_line(track: &Track, fix: &Fix, from: f64, to: f64) -> Option<Place> {
        let is_moving = fix.speed_kmh.is_some_and(|s| s > 5);
        let (mut start, end) = (from.max(0.0), to.min(track.length()));
        while start <= end {
            let near = |from: f64, to: f64| {
                track.project(fix.point, from, to.min(end)).filter(|p| p.offset <= NEAR)
            };
            if near(start, start + PIECE).is_some()
                && let Some(place) = near(start, start + PIECE + 2.0 * NEAR)
                && let Some((_, heading)) = track.at(place.along)
                && (!is_moving || fix.bearing.is_none_or(|b| turn(b, heading) <= MAX_TURN))
            {
                return Some(Place { along: place.along, point: fix.point, time: fix.time });
            }
            start += PIECE;
        }
        None
    }

    pub fn step(&mut self, track: &Track, fix: &Fix) -> Option<Event> {
        if fix.time <= self.last_time {
            return None;
        }
        let since = std::mem::replace(&mut self.last_time, fix.time);
        if fix.time - since > LOST_AFTER {
            self.restart(None);
        }
        let Some(on) = self.on else {
            // The first place may be the wrong pass of a loop: it only becomes a
            // start once the next one agrees.
            self.on = Self::on_line(track, fix, 0.0, track.length());
            return None;
        };
        // Since the last place on the line, or since the first one back on it.
        let reach = |place: Place| place.along + TOP_SPEED * (fix.time - place.time) as f64 + 100.0;
        let ahead = |place: Place| Self::on_line(track, fix, place.along - 40.0, reach(place));
        if self.points.is_empty() {
            if let Some(place) = ahead(on) {
                self.on = Some(place);
                return Some(Event::Normal(place));
            }
            if let Some(place) = Self::on_line(track, fix, 0.0, track.length()) {
                // Elsewhere on its line: the start was wrong, or it drives backwards.
                self.restart(Some(place));
                return None;
            }
        } else if fix.time - on.time > MAX_ABSENCE {
            self.restart(None);
            return None;
        } else if let Some(place) = ahead(self.back.unwrap_or(on)) {
            let Some(back) = self.back else {
                self.back = Some(place);
                return None;
            };
            if place.along < back.along + PROGRESS {
                return None;
            }
            let points = std::mem::take(&mut self.points);
            self.restart(Some(place));
            return Some(Event::Returned(Absence {
                exit: on,
                points,
                back: Some(back),
                last: fix.time,
            }));
        }
        let offset = track.project(fix.point, 0.0, track.length())?.offset;
        if offset < FAR && self.points.is_empty() {
            return None;
        }
        // It only crossed its line.
        if let Some(back) = self.back.take() {
            self.add(back.point);
        }
        self.add(fix.point);
        let points = self.points.clone();
        Some(Event::Away(Absence { exit: on, points, back: None, last: fix.time }))
    }

    fn add(&mut self, point: Point5) {
        let is_new = self.points.last().is_none_or(|last| gap(*last, point) >= SPACING);
        if is_new && self.points.len() < MAX_POINTS {
            self.points.push(point);
        }
    }
}
