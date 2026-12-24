//! What is counted in a quarter of an hour, and the sum of a day.

use std::collections::BTreeMap;

use super::cell::{Cell, Tally, class_of, gather, is_class_on_time, protect};
use super::directory::Directory;
use super::model::Series;
use crate::core::time::{Day, local_hour, local_time_on};

pub const QUARTER: i64 = 900;
/// Whether a carrier was being observed is noted by steps of five minutes.
pub const STEP: i64 = 300;

/// Trips of one line in one class of delay; `None` = cancelled.
pub type Key = (u32, Option<u8>);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quarter {
    pub counts: BTreeMap<Key, u32>,
    /// By carrier, one bit for each step in which its feed was read.
    pub seen: BTreeMap<String, u8>,
}

impl Quarter {
    /// `delay` in seconds; `None` = cancelled.
    pub fn count(&mut self, line: u32, delay: Option<i32>, trips: u32) {
        *self.counts.entry((line, delay.map(class_of))).or_default() += trips;
    }

    pub fn is_empty(&self) -> bool {
        self.counts.is_empty() && self.seen.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct LineDay {
    pub cell: Cell,
    pub hours: [Tally; 24],
}

/// The hours of a series in one day, then what has no hour.
pub const HOUR_ROWS: usize = 25;

#[derive(Clone, Debug, Default)]
pub struct DayTotals {
    pub day: Day,
    pub lines: BTreeMap<u32, LineDay>,
    pub network: BTreeMap<Series, Vec<Cell>>,
    /// Observed steps in each hour, by carrier.
    pub seen: BTreeMap<String, [u8; 24]>,
}

/// Steps in a day: 288, or 276 and 300 when the clocks change.
pub fn steps_in(day: Day) -> u32 {
    ((local_time_on(day + 1, 0) - local_time_on(day, 0)) / STEP) as u32
}

impl DayTotals {
    pub fn new(day: Day) -> Self {
        Self { day, ..Self::default() }
    }

    pub fn add(&mut self, start: i64, quarter: &Quarter, directory: &Directory) {
        let hour = usize::from(local_hour(start));
        for (carrier, mask) in &quarter.seen {
            let steps = self.seen.entry(carrier.clone()).or_default();
            steps[hour] = steps[hour].saturating_add(mask.count_ones() as u8);
        }
        for ((number, class), count) in &quarter.counts {
            let Some(line) = directory.line(*number) else { continue };
            let sum = self.lines.entry(*number).or_default();
            sum.cell.add(*class, *count);
            if let Some(class) = class {
                sum.hours[hour][0] += count;
                sum.hours[hour][1] += u32::from(is_class_on_time((*class).into())) * count;
            }
            if !self.network.contains_key(&line.series) {
                self.network.insert(line.series.clone(), vec![Cell::default(); HOUR_ROWS]);
            }
            if let Some(cells) = self.network.get_mut(&line.series) {
                cells[hour].add(*class, *count);
            }
        }
    }

    /// Takes out of each line what is too small to be kept with its date.
    /// Returns it by line: it only goes into the sum of the month.
    pub fn separate(&mut self) -> BTreeMap<u32, Cell> {
        for cells in self.network.values_mut() {
            if let Some((rest, hours)) = cells.split_last_mut() {
                protect(hours, rest);
            }
        }
        let mut small = BTreeMap::new();
        for (number, line) in &mut self.lines {
            let mut rest = Cell::default();
            gather(std::slice::from_mut(&mut line.cell), &mut rest);
            if !rest.is_empty() {
                small.insert(*number, rest);
            }
        }
        small
    }
}
