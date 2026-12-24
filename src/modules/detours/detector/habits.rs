//! Which parts of the planned lines are really driven.
//!
//! Without this memory, a shape that is wrong in the data of the operator looks
//! exactly like a detour. One byte for each 100 m of each shape: the last day a
//! vehicle was seen there. A shape is known by its content, so that a new
//! timetable does not make everything unknown.

use std::collections::HashMap;
use std::hash::Hasher;

use crate::core::geo::Point5;
use crate::core::time::Day;

const CELL_METERS: f64 = 100.0;
/// A part not driven for so long is not a habit any more.
pub const MEMORY_DAYS: i32 = 30;
/// Longest shape, in cells: 400 km.
const MAX_CELLS: usize = 4_000;
/// Many times the shapes of the largest operator that gives positions.
pub const MAX_SHAPES: usize = 40_000;

#[derive(Default)]
pub struct Habits {
    /// Day modulo 255, plus one; zero = never.
    pub shapes: HashMap<u64, Vec<u8>>,
    has_changed: bool,
}

/// The same from one version of the program to the next: it goes to the disk.
pub fn shape_hash(points: &[Point5]) -> u64 {
    let mut hash = Fnv(0xcbf2_9ce4_8422_2325);
    for p in points {
        hash.write(&p.lat.to_le_bytes());
        hash.write(&p.lon.to_le_bytes());
    }
    hash.finish()
}

pub struct Fnv(pub u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

fn mark(day: Day) -> u8 {
    (day.rem_euclid(255) + 1) as u8
}

fn is_recent(mark: u8, day: Day) -> bool {
    mark != 0 && (day.rem_euclid(255) - (i32::from(mark) - 1)).rem_euclid(255) <= MEMORY_DAYS
}

impl Habits {
    pub fn note(&mut self, shape: u64, along: f64, day: Day) {
        let cell = (along / CELL_METERS) as usize;
        if cell >= MAX_CELLS
            || (self.shapes.len() >= MAX_SHAPES && !self.shapes.contains_key(&shape))
        {
            return;
        }
        let cells = self.shapes.entry(shape).or_default();
        if cells.len() <= cell {
            cells.resize(cell + 1, 0);
        }
        if cells[cell] != mark(day) {
            cells[cell] = mark(day);
            self.has_changed = true;
        }
    }

    /// Was this part driven lately? Most of its inside must have been: its ends
    /// also belong to those who turn off.
    pub fn knows(&self, shape: u64, from: f64, to: f64, day: Day) -> bool {
        let Some(cells) = self.shapes.get(&shape) else { return false };
        let first = (from / CELL_METERS).ceil() as usize;
        let end = (to / CELL_METERS).floor() as usize;
        let middle = ((from + to) / 2.0 / CELL_METERS) as usize;
        let inside = if end > first { first..end } else { middle..middle + 1 };
        let is_driven = |cell: &usize| cells.get(*cell).is_some_and(|m| is_recent(*m, day));
        let count = inside.len();
        inside.filter(is_driven).count() * 10 >= count * 6
    }

    /// Forgets what is too old. The marks come round after 255 days.
    pub fn purge(&mut self, day: Day) {
        for cells in self.shapes.values_mut() {
            cells.iter_mut().filter(|m| !is_recent(**m, day)).for_each(|m| *m = 0);
        }
        self.shapes.retain(|_, cells| cells.iter().any(|m| *m != 0));
    }

    /// Something to write since the last call?
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.has_changed)
    }

    pub fn set_changed(&mut self) {
        self.has_changed = true;
    }

    pub fn bytes(&self) -> usize {
        self.shapes.values().map(|cells| cells.capacity() + 40).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_known_once_most_of_it_was_driven() {
        let mut habits = Habits::default();
        assert!(!habits.knows(1, 0.0, 1_000.0, 20_000));
        for along in [250.0, 350.0, 450.0, 550.0, 650.0] {
            habits.note(1, along, 20_000);
        }
        assert!(habits.knows(1, 100.0, 900.0, 20_000));
        assert!(habits.knows(1, 100.0, 900.0, 20_000 + MEMORY_DAYS));
        assert!(!habits.knows(1, 100.0, 900.0, 20_001 + MEMORY_DAYS));
        assert!(!habits.knows(1, 100.0, 3_000.0, 20_000));
        assert!(!habits.knows(2, 100.0, 900.0, 20_000));
    }

    #[test]
    fn old_marks_go_before_they_come_round() {
        let mut habits = Habits::default();
        habits.note(1, 0.0, 20_000);
        habits.purge(20_100);
        assert!(habits.shapes.is_empty());
        habits.note(1, 1e9, 20_000);
        assert!(habits.shapes.is_empty(), "too long to be a line");
    }
}
