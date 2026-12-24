//! Counters of one group of passages.

use std::collections::BTreeMap;

use crate::core::geo::{read_signed, read_varint, write_signed, write_varint};

/// Delays are kept in steps of 30 seconds, from 30 minutes early to 3 hours
/// late. Order is kept, so a median read from the steps is at most 15 seconds
/// away from the exact one.
pub const DELAY_STEP: i32 = 30;
const FIRST: i32 = -60;
const LAST: i32 = 360;
/// Statistics on fewer passages are not published.
pub const MINIMUM_SAMPLE: u64 = 5;

pub fn delay_step(seconds: i32) -> i16 {
    (f64::from(seconds) / f64::from(DELAY_STEP)).round().clamp(FIRST.into(), LAST.into()) as i16
}

/// Rank of a quantile among `count` sorted values: the smallest value such that
/// at least this share of them is not above it.
fn rank(count: u64, percent: u64) -> u64 {
    (count * percent).div_ceil(100).max(1) - 1
}

/// Enough values for a quantile: at least one must be beyond it, or it would be
/// the exact delay of the latest bus. Five for a median, ten for "9 out of 10".
fn allows(count: u64, percent: u64) -> bool {
    count >= MINIMUM_SAMPLE && count * (100 - percent) >= 100
}

/// A quantile of sorted values. `None` for a sample that is too small.
pub fn quantile<T: Copy>(sorted: &[T], percent: u64) -> Option<T> {
    let count = sorted.len() as u64;
    allows(count, percent).then(|| sorted[rank(count, percent) as usize])
}

/// A share of a sample, `None` when it is too small.
pub fn share(part: u64, count: u64) -> Option<f64> {
    (count >= MINIMUM_SAMPLE).then(|| part as f64 / count as f64)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    /// Measured passages by delay step.
    delays: BTreeMap<i16, u32>,
    pub on_time: u32,
    pub cancelled: u32,
}

impl Cell {
    pub fn add(&mut self, delay: i16, on_time: bool) {
        *self.delays.entry(delay).or_default() += 1;
        self.on_time += u32::from(on_time);
    }

    pub fn merge(&mut self, other: &Self) {
        for (delay, count) in &other.delays {
            *self.delays.entry(*delay).or_default() += count;
        }
        self.on_time += other.on_time;
        self.cancelled += other.cancelled;
    }

    /// Measured passages.
    pub fn count(&self) -> u64 {
        self.delays.values().map(|c| u64::from(*c)).sum()
    }

    /// Seconds.
    pub fn quantile(&self, percent: u64) -> Option<i32> {
        let count = self.count();
        if !allows(count, percent) {
            return None;
        }
        let wanted = rank(count, percent);
        let mut seen = 0;
        let found = self.delays.iter().find(|(_, c)| {
            seen += u64::from(**c);
            seen > wanted
        });
        found.map(|(delay, _)| i32::from(*delay) * DELAY_STEP)
    }

    pub fn on_time_share(&self) -> Option<f64> {
        share(self.on_time.into(), self.count())
    }

    pub(super) fn write(&self, out: &mut Vec<u8>) {
        write_varint(out, self.on_time.into());
        write_varint(out, self.cancelled.into());
        write_varint(out, self.delays.len() as u64);
        let mut last = 0;
        for (delay, count) in &self.delays {
            write_signed(out, i64::from(*delay) - last);
            last = i64::from(*delay);
            write_varint(out, u64::from(*count));
        }
    }

    pub(super) fn read(input: &mut &[u8]) -> Option<Self> {
        let count = |input: &mut &[u8]| u32::try_from(read_varint(input)?).ok();
        let mut cell = Self { on_time: count(input)?, cancelled: count(input)?, ..Self::default() };
        let mut delay = 0i64;
        for _ in 0..count(input)? {
            delay = delay.checked_add(read_signed(input)?)?;
            cell.delays.insert(i16::try_from(delay).ok()?, count(input)?);
        }
        Some(cell)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_match_a_sorted_list() {
        let mut seed = 3u64;
        for size in [5usize, 6, 9, 10, 11, 99, 1_000] {
            let mut cell = Cell::default();
            let mut exact: Vec<i32> = Vec::new();
            for _ in 0..size {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(7);
                let delay = (seed >> 40) as i32 % 1_900 - 300;
                exact.push(delay);
                cell.add(delay_step(delay), delay < 180);
            }
            exact.sort_unstable();
            for percent in [50, 90].into_iter().filter(|p| *p == 50 || size >= 10) {
                // The definition, by counting.
                let enough = |v: &&i32| {
                    exact.iter().filter(|d| d <= v).count() * 100 >= size * percent as usize
                };
                let expected = *exact.iter().find(enough).unwrap();
                assert_eq!(quantile(&exact, percent), Some(expected));
                let read = cell.quantile(percent).unwrap();
                assert!((read - expected).abs() <= DELAY_STEP / 2, "{read} for {expected}");
            }
            let mut bytes = Vec::new();
            cell.write(&mut bytes);
            assert_eq!(Cell::read(&mut &bytes[..]), Some(cell));
        }
    }

    #[test]
    fn small_samples_say_nothing() {
        let mut cell = Cell::default();
        (0..4).for_each(|_| cell.add(2, true));
        assert_eq!((cell.count(), cell.quantile(50), cell.on_time_share()), (4, None, None));
        cell.add(2, false);
        assert_eq!((cell.quantile(50), cell.on_time_share()), (Some(60), Some(0.8)));
        assert_eq!((quantile(&[1, 2, 3, 4], 50), share(1, 4)), (None, None));
        assert_eq!(quantile(&[1; 9], 90), None, "it would be the latest bus");
        assert_eq!(quantile(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 90), Some(9));
    }
}
