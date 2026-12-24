//! Finds the detours in the positions of the vehicles.
//!
//! 1. `walker` follows each trip along its planned line and tells when it leaves
//!    it and where it comes back.
//! 2. `branch` puts together the trips that did the same thing. Three different
//!    ones open a detour, if none drove the planned line in between.
//! 3. `habits` remembers which parts of the planned lines are really driven. What
//!    nobody ever drove is a mistake in the timetable, not a detour, unless the
//!    operator announces one there.
//! 4. Vehicles that drive the planned line again close it.

pub mod branch;
pub mod geometry;
pub mod habits;
pub mod path;
pub mod walker;

use std::collections::HashMap;
use std::hash::Hasher;

use super::model::{Fix, LineKey, State, TripKey};
use crate::core::geo::Track;
use crate::core::time::{local_day, service_origin};
use crate::timetable::Timetable;
use branch::{Branch, Trip, is_plausible};
use habits::{Fnv, Habits, shape_hash};
use walker::{Absence, Event, Walker};

/// Older positions say nothing about now.
const OLD_FIX: i64 = 120;
/// A trip not seen for so long is forgotten.
const WALKER_SECONDS: i64 = 900;
/// Enough for the bus of a whole country; the memory is bounded by these two.
const MAX_WALKERS: usize = 20_000;
const MAX_BRANCHES: usize = 400;

#[derive(Default)]
pub struct Detector {
    walkers: HashMap<TripKey, Walker>,
    pub habits: Habits,
    pub branches: Vec<Branch>,
    /// Version of the timetable that the walkers follow.
    version: u64,
    now: i64,
    next_id: u64,
}

/// Does the operator announce a detour there?
pub type Announced<'a> = &'a dyn Fn(&Branch) -> bool;

fn version_of(t: &Timetable) -> u64 {
    let mut hash = Fnv(0xcbf2_9ce4_8422_2325);
    hash.write(t.version.as_bytes());
    hash.finish()
}

fn new_id(count: u64, branch: &Branch) -> u64 {
    let mut hash = Fnv(count);
    hash.write(&branch.first.to_le_bytes());
    for p in &branch.path {
        hash.write(&p.lat.to_le_bytes());
        hash.write(&p.lon.to_le_bytes());
    }
    // Zero means "not shown". 53 bits, exact in every language.
    (hash.finish() >> 11).max(1)
}

impl Detector {
    /// What was known before the server stopped.
    pub fn restored(branches: Vec<Branch>, habits: Habits) -> Self {
        Self { branches, habits, ..Self::default() }
    }

    /// Takes in the positions of a refresh. True when what is shown changed.
    pub fn observe(
        &mut self,
        t: &Timetable,
        fixes: impl Iterator<Item = Fix>,
        now: i64,
        announced: Announced,
    ) -> bool {
        let version = version_of(t);
        // A replay that starts again goes back in time.
        if version != self.version || now < self.now - 60 {
            self.walkers.clear();
            self.version = version;
        }
        self.now = now;
        let mut has_changed = false;
        for fix in fixes {
            if now - fix.time <= OLD_FIX && fix.time <= now + 60 {
                has_changed |= self.follow(t, &fix, announced);
            }
        }
        self.walkers.retain(|_, walker| now - walker.last_time <= WALKER_SECONDS);
        self.branches.retain_mut(|branch| {
            let kept = branch.age(now);
            has_changed |= kept.unwrap_or(branch.is_shown());
            kept.is_some()
        });
        has_changed
    }

    fn follow(&mut self, t: &Timetable, fix: &Fix, announced: Announced) -> bool {
        let pattern = t.pattern_of(fix.trip);
        let begins = service_origin(fix.day) + i64::from(t.departure(fix.trip, 0));
        // Before its departure a vehicle may be anywhere.
        if pattern.is_straight == 1 || pattern.stop_count < 2 || fix.time < begins {
            return false;
        }
        let mut hash = Fnv(self.version);
        hash.write(&fix.trip.to_le_bytes());
        hash.write(&fix.day.to_le_bytes());
        let key = hash.finish();
        if self.walkers.len() >= MAX_WALKERS && !self.walkers.contains_key(&key) {
            return false;
        }
        let walker = self.walkers.entry(key).or_default();
        if fix.time <= walker.last_time {
            return false;
        }
        let shape = t.shape(pattern.shape);
        let track = Track::new(&shape);
        let Some(event) = walker.step(&track, fix) else { return false };
        if let Event::Normal(place) = event {
            // Only the shape is needed for most positions.
            self.habits.note(shape_hash(&shape), place.along, local_day(fix.time));
            if !self.branches.iter().any(|b| b.is_near(place.point)) {
                return false;
            }
        }
        let route = &t.routes[pattern.route as usize];
        let trip = Trip {
            key,
            track: &track,
            shape: &shape,
            line: LineKey { route_id: t.text(route.id).to_owned(), direction: pattern.direction },
            headsign: t.text(t.trips[fix.trip as usize].headsign),
        };
        match event {
            Event::Normal(place) => {
                let mut has_changed = false;
                for branch in self.branches.iter_mut().filter(|b| b.is_near(place.point)) {
                    if branch.is_driven_by(&trip, place) {
                        has_changed |= branch.note_normal(key, place.time);
                    }
                }
                has_changed
            }
            Event::Away(absence) => {
                let found =
                    self.branches.iter().position(|b| b.has_shape() && b.matches(&trip, &absence));
                found.is_some_and(|at| self.join(at, &trip, &absence, announced))
            }
            Event::Returned(absence) => {
                let ends = (t.along(pattern, 0), t.along(pattern, pattern.stop_count - 1));
                self.returned(&trip, &absence, ends, announced)
            }
        }
    }

    fn returned(
        &mut self,
        trip: &Trip,
        absence: &Absence,
        ends: (f64, f64),
        announced: Announced,
    ) -> bool {
        let plausible = absence.back.filter(|back| is_plausible(absence, *back, ends));
        let found =
            plausible.and_then(|_| self.branches.iter().position(|b| b.matches(trip, absence)));
        for (at, branch) in self.branches.iter_mut().enumerate() {
            if Some(at) != found {
                branch.withdraw(trip.key);
            }
        }
        let Some(back) = plausible else { return false };
        if let Some(at) = found {
            return self.join(at, trip, absence, announced);
        }
        if self.branches.len() < MAX_BRANCHES {
            self.branches.push(Branch::new(trip, absence, back));
            self.learn(self.branches.len() - 1, trip, absence);
        }
        false
    }

    /// Did vehicles drive the part left out, before?
    fn learn(&mut self, at: usize, trip: &Trip, absence: &Absence) {
        let branch = &mut self.branches[at];
        if let Some((from, to)) = branch.inside_on(trip.track) {
            let day = local_day(absence.last);
            branch.is_known |= self.habits.knows(shape_hash(trip.shape), from, to, day);
        }
    }

    fn join(&mut self, at: usize, trip: &Trip, absence: &Absence, announced: Announced) -> bool {
        self.branches[at].add(trip, absence);
        if self.branches[at].is_shown() {
            return true;
        }
        self.learn(at, trip, absence);
        // One direction may prove the other one.
        let allies: Vec<usize> = (0..self.branches.len())
            .filter(|&i| i != at && self.branches[i].supports(&self.branches[at]))
            .collect();
        let is_real = |b: &Branch| b.is_known || announced(b);
        let is_known = is_real(&self.branches[at])
            || allies.iter().any(|&i| self.branches[i].is_shown() || is_real(&self.branches[i]));
        if !is_known || !self.is_ready(at, &allies) {
            return false;
        }
        let is_opening = |i: &usize| !self.branches[*i].is_shown() && self.is_ready(*i, &[at]);
        let opening: Vec<usize> = allies.iter().copied().filter(is_opening).chain([at]).collect();
        for &i in &opening {
            self.branches[i].detour = self.detour_of(i);
        }
        // The same road left another way than before: the new way holds.
        let is_replaced = |i: usize| {
            let old = &self.branches[i];
            old.is_shown()
                && !old.is_demo
                && opening.iter().any(|&o| self.branches[o].replaces(old))
        };
        let mut replaced: Vec<bool> = (0..self.branches.len()).map(is_replaced).collect();
        replaced.reverse();
        self.branches.retain(|_| !replaced.pop().unwrap_or(false));
        true
    }

    fn is_ready(&self, at: usize, allies: &[usize]) -> bool {
        let allies: Vec<&Branch> = allies.iter().map(|&i| &self.branches[i]).collect();
        self.branches[at].is_ready(&allies)
    }

    /// The detour that a branch belongs to: a new one, or that of the other
    /// direction or of another line on the same road.
    fn detour_of(&mut self, at: usize) -> u64 {
        let opened = &self.branches[at];
        let same = self
            .branches
            .iter()
            .find(|b| b.is_shown() && !b.is_demo && b.state != State::Over && b.overlaps(opened));
        if let Some(branch) = same {
            return branch.detour;
        }
        self.next_id += 1;
        new_id(self.next_id, opened)
    }

    /// Ways around that everyone takes, but that nobody ever saw otherwise: the
    /// timetable differs from the road.
    pub fn differing(&self) -> usize {
        self.branches.iter().filter(|b| !b.is_shown() && b.is_ready(&[])).count()
    }

    /// Bytes held, for the measures.
    pub fn bytes(&self) -> usize {
        let branches: usize = self.branches.iter().map(Branch::bytes).sum();
        self.walkers.capacity() * (size_of::<(TripKey, Walker)>() + 1)
            + self.habits.bytes()
            + branches
    }
}
