//! One allowance of requests a day for all the carriers: the key is shared.

use std::path::PathBuf;
use std::sync::Mutex;

use tracing::warn;

use crate::core::time::{Day, local_day, local_minutes, local_time_on};

/// Between these minutes of the night, almost nothing runs.
const NIGHT: std::ops::Range<u16> = 90..270;
/// At night the feeds are read this many times less often.
const NIGHT_FACTOR: f64 = 4.0;
/// Longest stretch: beyond it the map would be empty anyway.
const MAX_FACTOR: f64 = 20.0;
/// Kept for the hourly checks of the timetables of one carrier.
const ARCHIVE_CHECKS: u32 = 24;
/// The count is written once every so many requests.
const SAVED_EVERY: u32 = 20;

#[derive(Default)]
struct Count {
    day: Day,
    used: u32,
    /// Requests per second when every feed is read as often as wanted.
    wanted: f64,
    carriers: u32,
}

pub(super) struct Budget {
    limit: u32,
    file: PathBuf,
    count: Mutex<Count>,
}

fn weight(minute: u16) -> f64 {
    if NIGHT.contains(&minute) { 1.0 / NIGHT_FACTOR } else { 1.0 }
}

impl Budget {
    /// Continues the count of today after a restart.
    pub(super) fn open(file: PathBuf, limit: u32, now: i64) -> Self {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let known = text.split_once(' ').and_then(|(day, used)| {
            Some((day.parse::<Day>().ok()?, used.trim().parse::<u32>().ok()?))
        });
        let day = local_day(now);
        let used = known.filter(|(d, _)| *d == day).map_or(0, |(_, used)| used);
        Self { limit, file, count: Mutex::new(Count { day, used, ..Count::default() }) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Count> {
        self.count.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Announces the feeds of a carrier by their wanted periods, in seconds.
    pub(super) fn expect(&self, periods: impl Iterator<Item = u32>) {
        let mut count = self.lock();
        count.wanted += periods.map(|p| 1.0 / f64::from(p.max(1))).sum::<f64>();
        count.carriers += 1;
    }

    /// Counts a request that is about to leave.
    pub(super) fn take(&self, now: i64) {
        let mut count = self.lock();
        let day = local_day(now);
        if count.day != day {
            (count.day, count.used) = (day, 0);
        }
        count.used += 1;
        if count.used.is_multiple_of(SAVED_EVERY)
            && let Err(error) = std::fs::write(&self.file, format!("{day} {}", count.used))
        {
            warn!(%error, "count of requests not saved");
        }
    }

    /// How much longer than wanted the periods must be, so that what is left
    /// lasts until midnight. The same for all: no carrier starves another.
    pub(super) fn stretch(&self, now: i64) -> f64 {
        let count = self.lock();
        let day = local_day(now);
        let used = if count.day == day { count.used } else { 0 };
        let left = self.limit.saturating_sub(used + ARCHIVE_CHECKS * count.carriers);
        let end = local_time_on(day + 1, 0);
        if count.wanted * (end - now) as f64 <= f64::from(left) {
            return 1.0;
        }
        // Not enough for the full pace: the night gives way first.
        let steps = (now..end).step_by(300);
        let weighted: f64 =
            steps.map(|t| weight(local_minutes(t)) * (end - t).min(300) as f64).sum();
        let factor = count.wanted * weighted / f64::from(left.max(1));
        factor.clamp(1.0, MAX_FACTOR) / weight(local_minutes(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lives a whole day at the pace that the budget gives: requests sent, then
    /// the stretch at noon and at three in the morning.
    fn day(limit: u32, periods: &[u32], start: i64) -> (u32, f64, f64) {
        let dir = tempfile::tempdir().unwrap();
        let budget = Budget::open(dir.path().join("requests"), limit, start);
        budget.expect(periods.iter().copied());
        let end = local_time_on(local_day(start) + 1, 0);
        let mut due: Vec<f64> = vec![start as f64; periods.len()];
        let (mut noon, mut night) = (0.0, 0.0);
        loop {
            let (at, next) =
                due.iter().copied().enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            if next as i64 >= end {
                return (budget.lock().used, noon, night);
            }
            let now = next as i64;
            budget.take(now);
            let stretch = budget.stretch(now);
            match local_minutes(now) {
                720 => noon = stretch,
                180..185 => night = stretch,
                _ => {}
            }
            due[at] = next + f64::from(periods[at]) * stretch;
        }
    }

    #[test]
    fn a_day_never_passes_the_limit() {
        let midnight = local_time_on(20_811, 0);
        let feeds = [20, 60, 300, 30, 120, 300, 90, 600, 90, 300];
        let (used, noon, night) = day(11_500, &feeds, midnight);
        assert!((11_000..=11_500).contains(&used), "{used}");
        assert!((1.0..1.6).contains(&noon) && night > 3.0 * noon, "{noon} {night}");
        // Two more carriers: everything slows down, the total does not move.
        let more = [&feeds[..], &[20, 60, 20, 60]].concat();
        let (used, slower, _) = day(11_500, &more, midnight);
        assert!(used <= 11_500 && slower > noon * 1.3, "{used} {slower}");
        // A start in the evening has more than enough.
        let budget = Budget::open("/nonexistent".into(), 11_500, midnight);
        budget.expect(feeds.into_iter());
        assert_eq!(budget.stretch(midnight + 20 * 3_600), 1.0);
    }

    #[test]
    fn a_restart_continues_the_count() {
        let dir = tempfile::tempdir().unwrap();
        let (file, now) = (dir.path().join("requests"), local_time_on(20_811, 10));
        let budget = Budget::open(file.clone(), 100, now);
        (0..40).for_each(|_| budget.take(now));
        assert_eq!(Budget::open(file.clone(), 100, now).lock().used, 40);
        assert_eq!(Budget::open(file, 100, now + 86_400).lock().used, 0);
    }
}
