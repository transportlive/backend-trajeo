//! What is usual on each section: a small histogram of the time that buses took,
//! for each kind of hour.

use std::collections::HashMap;

use super::model::{HOURS, Pass};
use super::sections::{Section, turn_between};
use crate::core::geo::{Point5, distance};
use crate::core::time::Day;

pub const BINS: usize = 16;
/// The bins grow by the same factor, from 90 km/h to 3 km/h.
const FASTEST_PACE: f64 = 0.04;
const FACTOR: f64 = 1.24;
/// Passages after which half of them are forgotten: the usual speed follows the
/// changes of the road, in some weeks where a bus passes every ten minutes.
const FULL: u32 = 200;
/// Less than this says nothing sure of what is usual.
const LEAST_PASSES: u32 = 20;
/// One bad day must not become the usual.
const LEAST_DAYS: u8 = 3;

/// A section at one kind of hour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub bins: [u8; BINS],
    /// Different days seen, up to 255.
    pub days: u8,
    /// The last of them.
    pub last_day: u16,
}

fn bin(pace: f64) -> usize {
    ((pace / FASTEST_PACE).ln() / FACTOR.ln()).clamp(0.0, BINS as f64 - 1.0) as usize
}

impl Cell {
    pub fn count(&self) -> u32 {
        self.bins.iter().map(|b| u32::from(*b)).sum()
    }

    fn add(&mut self, pace: f64, day: Day) {
        if self.count() >= FULL {
            self.bins.iter_mut().for_each(|b| *b /= 2);
        }
        let bin = &mut self.bins[bin(pace)];
        *bin = bin.saturating_add(1);
        let day = day as u16;
        if self.days == 0 || self.last_day != day {
            self.days = self.days.saturating_add(1);
            self.last_day = day;
        }
    }

    /// Seconds for one metre that half of the buses do better than, once enough
    /// of them were seen.
    pub fn usual(&self) -> Option<f64> {
        let count = self.count();
        if count < LEAST_PASSES || self.days < LEAST_DAYS {
            return None;
        }
        let half = f64::from(count) / 2.0;
        let mut before = 0.0;
        for (index, bin) in self.bins.iter().enumerate() {
            let inside = f64::from(*bin);
            if before + inside >= half {
                let share = (half - before) / inside;
                return Some(FASTEST_PACE * FACTOR.powf(index as f64 + share));
            }
            before += inside;
        }
        None
    }
}

/// What is known of a place, whatever the number of its section: numbers change
/// with each timetable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Learnt {
    pub middle: Point5,
    pub heading: u16,
    pub length: u16,
    pub hour: u8,
    pub cell: Cell,
}

/// By section, then by kind of hour.
#[derive(Default)]
pub struct References(Vec<Cell>);

/// Two sections closer than this, in the same direction, are the same one.
const SAME_METERS: f64 = 40.0;
const SAME_DEGREES: i32 = 40;

fn is_same(known: &Learnt, section: &Section) -> bool {
    let (a, b) = (f64::from(known.length), f64::from(section.length));
    away(known.middle, section.middle) <= SAME_METERS
        && turn_between(known.heading, section.heading) <= SAME_DEGREES
        && a.max(b) <= a.min(b) * 1.4
}

fn away(a: Point5, b: Point5) -> f64 {
    let degrees = |value: i32| f64::from(value) / 1e5;
    distance(degrees(a.lat), degrees(a.lon), degrees(b.lat), degrees(b.lon))
}

/// About 110 by 70 m.
fn square(point: Point5) -> (i32, i32) {
    (point.lat.div_euclid(100), point.lon.div_euclid(100))
}

impl References {
    pub fn learn(&mut self, pass: &Pass, hour: usize, day: Day) {
        if let Some(cell) = self.0.get_mut(pass.section as usize * HOURS + hour) {
            cell.add(f64::from(pass.pace), day);
        }
    }

    pub fn usual(&self, section: u32, hour: usize) -> Option<f64> {
        self.0.get(section as usize * HOURS + hour)?.usual()
    }

    /// Sections whose usual speed is known, at some kind of hour.
    pub fn known(&self) -> usize {
        self.0.chunks(HOURS).filter(|cells| cells.iter().any(|c| c.usual().is_some())).count()
    }

    /// Everything known, by place.
    pub fn export(&self, sections: &[Section]) -> Vec<Learnt> {
        let all = sections.iter().zip(self.0.chunks(HOURS));
        let cells = all.flat_map(|(section, cells)| {
            cells.iter().enumerate().filter(|(_, cell)| cell.days > 0).map(|(hour, cell)| Learnt {
                middle: section.middle,
                heading: section.heading,
                length: section.length,
                hour: hour as u8,
                cell: *cell,
            })
        });
        cells.collect()
    }

    /// Gives what is known of the places to the sections found there. The rest is
    /// forgotten: no line uses it any more.
    pub fn import(sections: &[Section], known: &[Learnt]) -> Self {
        let mut cells = vec![Cell::default(); sections.len() * HOURS];
        let mut near: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (index, section) in sections.iter().enumerate() {
            near.entry(square(section.middle)).or_default().push(index as u32);
        }
        for known in known.iter().filter(|k| usize::from(k.hour) < HOURS) {
            let (row, column) = square(known.middle);
            let around = (0..9).filter_map(|i| near.get(&(row + i / 3 - 1, column + i % 3 - 1)));
            let same = around.flatten().filter(|&&s| is_same(known, &sections[s as usize]));
            let nearest = same.min_by(|&&a, &&b| {
                let gap = |s: u32| away(known.middle, sections[s as usize].middle);
                gap(a).total_cmp(&gap(b))
            });
            if let Some(&section) = nearest {
                cells[section as usize * HOURS + usize::from(known.hour)] = known.cell;
            }
        }
        Self(cells)
    }

    /// Bytes held in memory.
    pub fn memory(&self) -> usize {
        self.0.capacity() * size_of::<Cell>()
    }
}
