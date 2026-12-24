//! One way around, seen by several trips: from the first one that leaves the
//! planned line to those that come back to it for good.

use std::collections::VecDeque;

use super::super::model::{LineKey, State, TRIPS_TO_OPEN, TripKey, Way};
use super::geometry::{Bounds, gap, length, locate, samples, to_line};
use super::path::{follows, merge};
use super::walker::{Absence, NEAR, Place};
use crate::core::geo::{Point5, Track, slice_shape};

/// Planned line kept on each side of the skipped part, metres.
const MARGIN: f64 = 1_000.0;
/// Trips whose points are kept, to draw the path.
const MAX_RUNS: usize = 12;
/// Points of a trip are forgotten after this long.
pub const RAW_SECONDS: i64 = 4 * 3_600;
/// Without any vehicle for so long, nobody knows.
const SILENT_SECONDS: i64 = 2 * 3_600;
/// Longer than a weekend on a line that only runs on working days.
const FORGET_SECONDS: i64 = 80 * 3_600;
/// How long the return to normal is told.
const FAREWELL_SECONDS: i64 = 1_800;
const NORMAL_TO_END: usize = 2;
const NORMAL_TO_CLOSE: usize = 3;
const MAX_DOUBTS: usize = 3;
/// Shorter, it is a junction, a bus station or a car park.
const MIN_SKIPPED: f64 = 150.0;
const MAX_SKIPPED: f64 = 15_000.0;
/// Two trips left at the same place if what they allow overlaps, within this.
const SLACK: f64 = 60.0;

/// Who drives, and on which line.
pub struct Trip<'a> {
    pub key: TripKey,
    pub track: &'a Track,
    pub shape: &'a [Point5],
    pub line: LineKey,
    pub headsign: &'a str,
}

#[derive(Clone)]
struct Run {
    key: TripKey,
    time: i64,
    points: Vec<Point5>,
    is_complete: bool,
}

pub struct Branch {
    /// Of the detour it belongs to; zero = not shown.
    pub detour: u64,
    pub is_demo: bool,
    /// Planned line around the skipped part.
    pub reference: Vec<Point5>,
    track: Track,
    bounds: Bounds,
    /// The real junctions are between these distances along the reference.
    pub exit: (f64, f64),
    pub back: (f64, f64),
    runs: VecDeque<Run>,
    normals: Vec<(TripKey, i64)>,
    /// Last passage on the planned line.
    last_normal: i64,
    /// How often vehicles went back and forth between both ways.
    doubts: usize,
    pub path: Vec<Point5>,
    pub lines: Vec<(LineKey, String)>,
    pub trips: u32,
    pub first: i64,
    pub last: i64,
    pub ended: Option<i64>,
    pub state: State,
    /// The skipped part was driven before: this is a change, not a wrong shape.
    pub is_known: bool,
}

/// Is it long enough, and is the way around credible?
pub fn is_plausible(absence: &Absence, back: Place, ends: (f64, f64)) -> bool {
    let skipped = back.along - absence.exit.along;
    let points = absence.points.iter().copied();
    let way: Vec<Point5> =
        [absence.exit.point].into_iter().chain(points).chain([back.point]).collect();
    let driven = length(&way);
    // At the ends of the line, vehicles turn, wait and change platform.
    let is_inside = absence.exit.along >= ends.0 + 60.0 && back.along <= ends.1 - 60.0;
    is_inside
        && (MIN_SKIPPED..=MAX_SKIPPED).contains(&skipped)
        && driven >= skipped * 0.3
        && driven <= skipped * 8.0 + 1_000.0
}

/// How far after `place` the real junction may be: the next position was `next`.
fn reach(place: Point5, next: Option<&Point5>) -> f64 {
    next.map_or(0.0, |next| gap(place, *next) * 1.4 + 20.0)
}

impl Branch {
    pub fn new(trip: &Trip, absence: &Absence, back: Place) -> Self {
        let from = (absence.exit.along - MARGIN).max(0.0);
        let to = (back.along + MARGIN).min(trip.track.length());
        let reference = slice_shape(trip.shape, from, to);
        let (exit, end) = (absence.exit.along - from, back.along - from);
        let mut branch = Self::restored(
            reference,
            (exit, exit + reach(absence.exit.point, absence.points.first())),
            (end - reach(back.point, absence.points.last()), end),
        );
        branch.first = absence.exit.time;
        branch.add(trip, absence);
        branch
    }

    /// Without its trips, as it comes from the disk.
    pub fn restored(reference: Vec<Point5>, exit: (f64, f64), back: (f64, f64)) -> Self {
        let track = Track::new(&reference);
        let none = Bounds { west: 0, south: 0, east: 0, north: 0 };
        Self {
            detour: 0,
            is_demo: false,
            bounds: Bounds::of(&reference).unwrap_or(none),
            reference,
            track,
            exit,
            back,
            runs: VecDeque::new(),
            normals: Vec::new(),
            last_normal: 0,
            doubts: 0,
            path: Vec::new(),
            lines: Vec::new(),
            trips: 0,
            first: 0,
            last: 0,
            ended: None,
            state: State::Active,
            is_known: false,
        }
    }

    pub fn is_shown(&self) -> bool {
        self.detour != 0
    }

    pub fn is_near(&self, point: Point5) -> bool {
        self.bounds.is_near(point, 60)
    }

    /// The last place where every trip was on the planned line, and the first one
    /// where all of them were back.
    pub fn section(&self) -> (f64, f64) {
        (self.exit.0, self.back.1)
    }

    pub fn skipped(&self) -> Vec<Point5> {
        slice_shape(&self.reference, self.exit.0, self.back.1)
    }

    /// The inside of the skipped part, where only a vehicle that drives it can be.
    pub fn inside(&self) -> (f64, f64) {
        // The junctions are somewhere after the last place on the line.
        let (from, to) = (self.exit.1.max(self.exit.0), self.back.0.min(self.back.1));
        if to - from > 60.0 {
            return (from, to);
        }
        let (from, to) = self.section();
        let margin = (to - from) * 0.25;
        (from + margin, to - margin)
    }

    /// Between which distances along the reference a trip left it: it was still on
    /// its own line at `place`, and `reach` metres later it was not. Another line
    /// may only join the road of the reference in between.
    fn junction(
        &self,
        track: &Track,
        place: Place,
        reach: f64,
        limits: (f64, f64),
    ) -> Option<(f64, f64)> {
        let step = if reach < 0.0 { -20.0 } else { 20.0 };
        let count = (reach / step) as u32;
        let mut along = place.along;
        for i in 0..=count {
            let point = if i == 0 { place.point } else { track.at(along)?.0 };
            let found = self.track.project(point, limits.0, limits.1)?;
            if found.offset <= NEAR + 10.0 {
                let end = found.along + reach - (along - place.along);
                return Some((found.along.min(end), found.along.max(end)));
            }
            along += step;
        }
        None
    }

    /// Does this absence tell the same story? Gives the new limits of the ends.
    fn meets(&self, trip: &Trip, absence: &Absence) -> Option<((f64, f64), (f64, f64))> {
        let overlap = |a: (f64, f64), b: (f64, f64)| {
            let (low, high) = (a.0.max(b.0), a.1.min(b.1));
            (low <= high + SLACK).then_some((low, high))
        };
        let ahead = reach(absence.exit.point, absence.points.first());
        let exit = self.junction(trip.track, absence.exit, ahead, (0.0, self.back.1))?;
        let (low, high) = overlap(self.exit, exit)?;
        let exit = (low, high.max(low));
        let mut back = self.back;
        if let Some(place) = absence.back {
            let behind = reach(place.point, absence.points.last());
            let limits = (exit.0, self.track.length());
            let found = self.junction(trip.track, place, -behind, limits)?;
            let (low, high) = overlap(self.back, found)?;
            back = (low.min(high), high);
        }
        (back.1 - exit.0 >= MIN_SKIPPED).then_some((exit, back))
    }

    /// Where the inside of the skipped part is on the line of a trip.
    pub fn inside_on(&self, track: &Track) -> Option<(f64, f64)> {
        let (from, to) = self.inside();
        locate(&samples(&self.track, from, to, 150.0), track, NEAR + 10.0)
    }

    /// Is this the same way around?
    pub fn matches(&self, trip: &Trip, absence: &Absence) -> bool {
        if !follows(&absence.points, &self.path) || self.meets(trip, absence).is_none() {
            return false;
        }
        match absence.back {
            Some(back) => {
                let ends = [absence.exit.point].into_iter().chain(absence.points.iter().copied());
                let driven: Vec<Point5> = ends.chain([back.point]).collect();
                follows(&self.path, &driven)
            }
            // Not back yet: enough of it to be sure.
            None => absence.points.len() >= 2 && length(&absence.points) >= MIN_SKIPPED,
        }
    }

    pub fn add(&mut self, trip: &Trip, absence: &Absence) {
        if let Some((exit, back)) = self.meets(trip, absence) {
            (self.exit, self.back) = (exit, back);
        }
        let run = Run {
            key: trip.key,
            time: absence.last,
            points: absence.points.clone(),
            is_complete: absence.back.is_some(),
        };
        match self.runs.iter_mut().find(|r| r.key == trip.key) {
            // It was still away the last time.
            Some(old) if old.is_complete && !run.is_complete => return,
            Some(old) => *old = run,
            None => {
                self.trips += 1;
                self.runs.push_back(run);
                if self.runs.len() > MAX_RUNS {
                    self.runs.pop_front();
                }
            }
        }
        if !self.lines.iter().any(|(line, _)| *line == trip.line) {
            self.lines.push((trip.line.clone(), trip.headsign.to_owned()));
            self.lines.sort();
        }
        self.last = self.last.max(absence.last);
        if !self.is_shown() && self.runs.len() == 1 && !self.normals.is_empty() {
            self.doubts += 1;
            self.first = absence.exit.time;
        }
        // One lost vehicle does not close the road again.
        if self.state != State::Over || self.runs.len() >= 2 {
            self.normals.clear();
            self.ended = None;
            self.state = State::Active;
            self.draw();
        }
    }

    /// It turned out to go elsewhere.
    pub fn withdraw(&mut self, key: TripKey) {
        let before = self.runs.len();
        self.runs.retain(|r| r.key != key || r.is_complete);
        self.trips -= (before - self.runs.len()) as u32;
    }

    fn draw(&mut self) {
        let complete = self.runs.iter().filter(|r| r.is_complete);
        let runs: Vec<&[Point5]> = complete.map(|r| r.points.as_slice()).collect();
        // After a restart, the first trips do not say more than what was saved.
        if runs.len() < TRIPS_TO_OPEN && self.trips as usize > self.runs.len() {
            return;
        }
        let at = |along: f64| self.track.at(along).map(|(point, _)| point);
        if let Some((start, end)) = at(self.exit.0).zip(at(self.back.1)) {
            self.path = merge(&runs, start, end);
        }
    }

    /// Close to be shown: a trip that is still away counts already.
    pub fn has_shape(&self) -> bool {
        self.is_shown() || self.runs.iter().filter(|r| r.is_complete).count() >= 2
    }

    /// Trips that did it since a time.
    pub fn trips_since(&self, time: i64) -> usize {
        self.runs.iter().filter(|r| r.time > time).count()
    }

    /// Enough different trips? Those of the other direction may help, as long as
    /// nobody drove the planned line either way in between.
    pub fn is_ready(&self, allies: &[&Self]) -> bool {
        // More are needed where both ways are in use.
        let doubts: usize = allies.iter().map(|b| b.doubts).sum::<usize>() + self.doubts;
        let clear = allies.iter().map(|b| b.last_normal).fold(self.last_normal, i64::max);
        let together =
            allies.iter().map(|b| b.trips_since(clear)).sum::<usize>() + self.trips_since(clear);
        let is_enough =
            |trips: usize, doubts: usize| trips >= TRIPS_TO_OPEN + doubts.min(MAX_DOUBTS);
        self.has_shape() && (is_enough(self.runs.len(), self.doubts) || is_enough(together, doubts))
    }

    /// The same road closed, seen by those who drive the other way.
    pub fn supports(&self, other: &Self) -> bool {
        self.overlaps(other) && follows(&self.path, &other.path) && follows(&other.path, &self.path)
    }

    /// A vehicle on its own planned line, at this point. True when it proves that
    /// the skipped part is open.
    pub fn is_driven_by(&self, trip: &Trip, place: Place) -> bool {
        let (from, to) = self.inside();
        let Some(found) = self.track.project(place.point, from, to) else { return false };
        // Not at the very end of the inside, where the junction may be.
        let is_inside = found.along > from + 1.0 && found.along < to - 1.0;
        if !is_inside || found.offset > NEAR {
            return false;
        }
        // Another line may only share a street with it.
        self.inside_on(trip.track).is_some()
    }

    /// True when the state changed.
    pub fn note_normal(&mut self, key: TripKey, time: i64) -> bool {
        if self.is_demo || time <= self.last || self.runs.iter().any(|r| r.key == key) {
            return false;
        }
        let is_noted = self.normals.iter().any(|(known, _)| *known == key);
        if is_noted {
            return false;
        }
        self.normals.push((key, time));
        self.last_normal = self.last_normal.max(time);
        if !self.is_shown() {
            // The road is open: what was seen before was not a detour.
            self.runs.clear();
            self.trips = 0;
            self.normals.truncate(1);
            return false;
        }
        let before = self.state;
        self.state = match self.normals.len() {
            n if n >= NORMAL_TO_CLOSE => State::Over,
            n if n >= NORMAL_TO_END => State::Ending,
            _ => before,
        };
        if self.state == State::Over && self.ended.is_none() {
            self.ended = self.normals.first().map(|(_, time)| *time);
            self.runs.clear();
        }
        self.normals.truncate(NORMAL_TO_CLOSE);
        self.state != before
    }

    /// Lets time pass. `None` = nothing left to remember, else whether what is
    /// shown changed.
    pub fn age(&mut self, now: i64) -> Option<bool> {
        if self.is_demo {
            return Some(false);
        }
        let oldest = now - RAW_SECONDS;
        self.runs.retain(|r| r.time >= oldest);
        if !self.is_shown() {
            return (self.last >= oldest).then_some(false);
        }
        let seen = self.normals.last().map_or(self.last, |(_, time)| self.last.max(*time));
        let before = self.state;
        match self.state {
            State::Over if now - seen > FAREWELL_SECONDS => return None,
            // The last ones drove as planned: nothing says otherwise since.
            State::Ending if now - seen > SILENT_SECONDS => {
                self.state = State::Over;
                self.ended = self.normals.first().map(|(_, time)| *time);
            }
            State::Active if now - seen > SILENT_SECONDS => self.state = State::Unknown,
            State::Unknown if now - seen > FORGET_SECONDS => return None,
            _ => {}
        }
        Some(self.state != before)
    }

    /// Do both leave out mostly the same road, whatever the direction?
    pub fn overlaps(&self, other: &Self) -> bool {
        let (mine, theirs) = (self.skipped(), other.skipped());
        let (short, long) =
            if length(&mine) <= length(&theirs) { (mine, theirs) } else { (theirs, mine) };
        let track = Track::new(&short);
        let points = samples(&track, 0.0, track.length(), 50.0);
        let shared = points.iter().filter(|(p, _)| to_line(*p, &long).0 <= 40.0).count();
        shared * 2 >= points.len()
    }

    /// The same part in the same direction, by another way: the newer one holds.
    pub fn replaces(&self, older: &Self) -> bool {
        older.last < self.first
            && older
                .inside_on(&self.track)
                .is_some_and(|(start, end)| start < self.back.1 && end > self.exit.0)
    }

    pub fn way(&self) -> Way {
        Way {
            path: self.path.clone(),
            skipped: self.skipped(),
            lines: self.lines.clone(),
            trips: self.trips,
            state: self.state,
        }
    }

    /// Bytes held, for the measures.
    pub fn bytes(&self) -> usize {
        let points: usize = self.runs.iter().map(|r| r.points.capacity() + 6).sum();
        size_of::<Self>() + (points + self.path.capacity()) * 8 + self.reference.capacity() * 32
    }
}
