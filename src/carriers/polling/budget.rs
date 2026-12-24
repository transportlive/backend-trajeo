//! One allowance of requests a day for all the carriers: the key is shared. It is
//! never passed, and goes first where somebody looks.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use tracing::warn;

use super::super::model::FeedKind;
use crate::core::time::{Day, local_day, local_minutes, local_time_on};

/// Between these minutes of the night, almost nothing runs.
const NIGHT: std::ops::Range<u16> = 90..270;
/// At night the share above the least pace is this many times smaller.
const NIGHT_FACTOR: f64 = 4.0;
/// Requests for one new publication of positions, failed attempts included.
const ATTEMPTS: f64 = 1.3;
/// The count is written once every so many requests, or more often when few are
/// allowed.
const SAVED_EVERY: u32 = 20;
/// With a tiny allowance: seconds between two positions while somebody looks.
const BURST_PERIOD: f64 = 60.0;
/// Positions start again only when this many requests are there: five minutes of
/// movement, rather than one still picture now and then.
const BURST_LEAST: f64 = 5.0;
/// Part of what is left that the positions may use in one go.
const BURST_SHARE: f64 = 0.125;

/// Nobody looks at every hour of the day: more is given now than an equal share.
const CONFIDENCE: f64 = 1.5;

const HOUR: f64 = 3_600.0;
const DAY: f64 = 86_400.0;

/// What one feed would like, in seconds between two requests.
#[derive(Clone, Copy, Debug)]
pub(super) struct Need {
    /// Measured positions.
    pub(super) is_live: bool,
    /// The least that the statistics, the detours and the traffic need.
    pub(super) floor: f64,
    /// When nobody looks.
    pub(super) quiet: f64,
    /// While somebody looks.
    pub(super) wished: f64,
    /// Requests of the other feeds for one of this one, with a tiny allowance.
    pub(super) weight: f64,
    pub(super) is_watched: bool,
}

impl Need {
    pub(super) fn new(kind: FeedKind, is_live: bool, wished: f64) -> Self {
        let (floor, quiet, weight): (f64, f64, f64) = match kind {
            // The traffic joins two positions 90 seconds apart at most, the
            // detours lose a vehicle after 180.
            _ if is_live => (60.0, 60.0, 0.0),
            FeedKind::Positions => (120.0, 120.0, 0.0),
            // The statistics count five minutes at a time.
            FeedKind::TripUpdates => (300.0, wished * 2.0, 2.0),
            FeedKind::WaitingTimes => (600.0, 600.0, 2.0),
            FeedKind::Alerts => (600.0, wished, 1.0),
        };
        let floor = floor.max(wished);
        Self {
            is_live,
            floor,
            quiet: quiet.clamp(wished, floor),
            wished,
            weight,
            is_watched: false,
        }
    }

    fn target(&self) -> f64 {
        if self.is_watched { self.wished } else { self.quiet }
    }

    /// Requests per second at a period.
    fn rate(&self, period: f64) -> f64 {
        if self.is_live { ATTEMPTS / period } else { 1.0 / period }
    }
}

/// The answer to: when may this feed be asked?
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Pace {
    /// As often as wished: there is enough for the whole day.
    Free,
    /// Every so many seconds on average.
    Every(f64),
    /// Not now.
    Closed,
}

#[derive(Default)]
struct Count {
    day: Day,
    used: u32,
    archives: u32,
    needs: Vec<Need>,
    /// Requests for positions saved for the next visit, with a tiny allowance.
    purse: f64,
    purse_at: f64,
    is_open: bool,
}

pub(super) struct Budget {
    limit: u32,
    carriers: u32,
    file: PathBuf,
    count: Mutex<Count>,
}

fn weight(minute: u16) -> f64 {
    if NIGHT.contains(&minute) { 1.0 / NIGHT_FACTOR } else { 1.0 }
}

/// Seconds until midnight, and the same with the night counted for less.
fn time_left(now: f64) -> (f64, f64) {
    let start = now as i64;
    let end = local_time_on(local_day(start) + 1, 0);
    let steps = (start..end).step_by(300);
    let weighted = steps.map(|t| weight(local_minutes(t)) * (end - t).min(300) as f64).sum();
    (((end - start) as f64).max(1.0), f64::max(weighted, 1.0))
}

impl Budget {
    /// Continues the count of today after a restart.
    pub(super) fn open(file: PathBuf, limit: u32, carriers: u32, now: f64) -> Self {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let known = text.split_once(' ').and_then(|(day, used)| {
            Some((day.parse::<Day>().ok()?, used.trim().parse::<u32>().ok()?))
        });
        let day = local_day(now as i64);
        let used = known.filter(|(d, _)| *d == day).map_or(0, |(_, used)| used);
        Self { limit, carriers, file, count: Mutex::new(Count { day, used, ..Count::default() }) }
    }

    fn lock(&self) -> MutexGuard<'_, Count> {
        self.count.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The count of the day of `now`.
    fn today(&self, now: f64) -> MutexGuard<'_, Count> {
        let mut count = self.lock();
        let day = local_day(now as i64);
        if count.day != day {
            (count.day, count.used, count.archives) = (day, 0, 0);
        }
        count
    }

    /// Announces a feed. Returns its number.
    pub(super) fn expect(&self, need: Need) -> usize {
        let mut count = self.lock();
        count.needs.push(need);
        count.needs.len() - 1
    }

    /// What a feed wishes changes with its rhythm and with who looks.
    pub(super) fn set(&self, feed: usize, wished: f64, is_watched: bool) {
        if let Some(need) = self.lock().needs.get_mut(feed) {
            (need.wished, need.is_watched) = (wished.min(need.floor), is_watched);
        }
    }

    /// Requests that a whole day needs: at the least pace, then at the wished one.
    pub(super) fn wanted(&self) -> (f64, f64) {
        let count = self.lock();
        let of = |period: fn(&Need) -> f64| -> f64 {
            count.needs.iter().map(|n| n.rate(period(n)) * DAY).sum()
        };
        let archives = f64::from(self.carriers) * 24.0;
        (of(|n| n.floor) + archives, of(|n| n.wished) + archives)
    }

    /// The allowance does not even give the least pace: only what somebody looks
    /// at is asked, and nothing is measured regularly.
    pub(super) fn is_tiny(&self) -> bool {
        f64::from(self.limit) < self.wanted().0
    }

    /// Seconds between two checks of the timetables.
    pub(super) fn archive_period(&self) -> f64 {
        if self.is_tiny() { DAY } else { HOUR }
    }

    /// Kept for the timetables until midnight.
    fn reserve(&self, count: &Count, is_tiny: bool, left: f64) -> u32 {
        if is_tiny {
            self.carriers.saturating_sub(count.archives)
        } else {
            self.carriers * (left / HOUR).ceil() as u32
        }
    }

    /// Counts a request that is about to leave, if it may.
    #[must_use]
    pub(super) fn take(&self, feed: usize, now: f64) -> bool {
        let is_tiny = self.is_tiny();
        let mut count = self.today(now);
        let reserve = if is_tiny { self.reserve(&count, true, 0.0) } else { 0 };
        if count.needs.get(feed).is_some_and(|n| n.is_live) {
            count.purse -= 1.0;
        }
        self.count(&mut count, reserve)
    }

    #[must_use]
    pub(super) fn take_archive(&self, now: f64) -> bool {
        let mut count = self.today(now);
        count.archives += 1;
        self.count(&mut count, 0)
    }

    fn count(&self, count: &mut Count, reserve: u32) -> bool {
        if count.used.saturating_add(reserve) >= self.limit {
            return false;
        }
        // Written ahead: a stop in between counts too many, never too few.
        let block = (self.limit / 500).clamp(1, SAVED_EVERY);
        if count.used.is_multiple_of(block) {
            let text = format!("{} {}", count.day, count.used + block);
            if let Err(error) = std::fs::write(&self.file, text) {
                warn!(%error, "count of requests not saved");
            }
        }
        count.used += 1;
        true
    }

    /// How often a feed may be asked, so that what is left lasts until midnight.
    pub(super) fn pace(&self, feed: usize, now: f64) -> Pace {
        let is_tiny = self.is_tiny();
        let mut count = self.today(now);
        let (time, weighted) = time_left(now);
        let reserve = self.reserve(&count, is_tiny, time);
        let left = f64::from(self.limit.saturating_sub(count.used + reserve));
        let Some(need) = count.needs.get(feed).copied() else { return Pace::Closed };
        if left < 1.0 {
            return Pace::Closed;
        }
        if is_tiny {
            return count.tiny_pace(&need, left, time, now);
        }
        let floor: f64 = count.needs.iter().map(|n| n.rate(n.floor)).sum();
        let extra = |n: &Need| n.rate(n.target()) - n.rate(n.floor);
        let wanted: f64 = count.needs.iter().map(extra).sum();
        // The least pace of everything comes first, until the end of the day.
        let spare = left - floor * time;
        if spare < 0.0 {
            return Pace::Every(need.floor * floor * time / left);
        }
        if spare >= wanted * time {
            return if need.is_live && need.is_watched {
                Pace::Free
            } else {
                Pace::Every(need.target())
            };
        }
        let share =
            (spare / (wanted * weighted) * CONFIDENCE).min(1.0) * weight(local_minutes(now as i64));
        let rate = need.rate(need.floor) + share * extra(&need);
        Pace::Every(need.rate(1.0) / rate)
    }
}

impl Count {
    /// Half for the positions, by visits; half for delays, waiting times and
    /// alerts, which stay useful much longer. All of it only while somebody looks.
    fn tiny_pace(&mut self, need: &Need, left: f64, time: f64, now: f64) -> Pace {
        let half = left / 2.0;
        let most = (left * BURST_SHARE).max(1.0);
        let is_first = self.purse_at == 0.0;
        let gained = (now - self.purse_at).max(0.0) * half / time;
        self.purse = if is_first { most } else { (self.purse + gained).min(most) };
        self.purse_at = now;
        if need.is_live {
            let least = if self.is_open { 1.0 } else { BURST_LEAST.min(most) };
            self.is_open = self.purse >= least;
            let may = self.is_open && need.is_watched;
            return if may { Pace::Every(BURST_PERIOD.max(need.wished)) } else { Pace::Closed };
        }
        if !need.is_watched || need.weight == 0.0 {
            return Pace::Closed;
        }
        let all: f64 = self.needs.iter().map(|n| n.weight).sum();
        Pace::Every((time * all / (half * need.weight)).max(need.quiet))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIDNIGHT_DAY: Day = 20_811;

    fn budget(limit: u32) -> (tempfile::TempDir, Budget) {
        let dir = tempfile::tempdir().unwrap();
        let budget = Budget::open(dir.path().join("requests"), limit, 1, midnight());
        budget.expect(Need::new(FeedKind::Positions, true, 15.0));
        budget.expect(Need::new(FeedKind::TripUpdates, false, 60.0));
        budget.expect(Need::new(FeedKind::Alerts, false, 300.0));
        (dir, budget)
    }

    fn midnight() -> f64 {
        local_time_on(MIDNIGHT_DAY, 0) as f64
    }

    fn seconds(pace: Pace) -> f64 {
        let Pace::Every(seconds) = pace else { panic!("{pace:?}") };
        seconds
    }

    #[test]
    fn what_somebody_looks_at_comes_first() {
        let (_dir, b) = budget(5_000);
        let noon = midnight() + 43_200.0;
        for _ in 0..2_500 {
            assert!(b.take(1, noon));
        }
        assert_eq!(seconds(b.pace(0, noon)), 60.0, "nobody looks");
        b.set(0, 15.0, true);
        b.set(1, 60.0, true);
        let watched = seconds(b.pace(0, noon));
        assert!((15.0..40.0).contains(&watched), "{watched}");
        // In the evening there is more than enough.
        assert_eq!(b.pace(0, midnight() + 82_800.0), Pace::Free);
        assert_eq!(seconds(b.pace(1, midnight() + 82_800.0)), 60.0);
    }

    #[test]
    fn the_limit_is_never_passed_even_when_it_is_very_small() {
        for limit in [0, 3, 95, 11_500] {
            let (_dir, b) = budget(limit);
            let sent = (0..20_000).filter(|_| b.take(1, midnight())).count() as u32;
            let archives = (0..100).filter(|_| b.take_archive(midnight())).count() as u32;
            assert!(sent + archives <= limit, "{limit}: {sent} {archives}");
            assert_eq!(b.pace(0, midnight()), Pace::Closed);
            // The next day starts again.
            assert_eq!(b.take(1, midnight() + 90_000.0), limit > 1);
        }
    }

    #[test]
    fn a_restart_never_forgets_a_request() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("requests");
        for (limit, most) in [(95, 0), (11_500, 20)] {
            let _ = std::fs::remove_file(&file);
            let open = |now| Budget::open(file.clone(), limit, 0, now);
            let first = open(midnight());
            assert_eq!((0..41).filter(|_| first.take(0, midnight())).count(), 41);
            let used = open(midnight()).lock().used;
            assert!((41..=41 + most).contains(&used), "{used}");
            assert_eq!(open(midnight() + 90_000.0).lock().used, 0);
        }
    }

    #[test]
    fn a_tiny_allowance_is_kept_for_the_visits() {
        let (_dir, b) = budget(95);
        assert!(b.is_tiny());
        let morning = midnight() + 7.0 * HOUR;
        assert!((0..3).all(|feed| b.pace(feed, morning) == Pace::Closed), "nobody looks");
        (0..3).for_each(|feed| b.set(feed, 15.0, true));
        let mut visit = 0;
        while b.pace(0, morning) == Pace::Every(60.0) {
            assert!(b.take(0, morning));
            visit += 1;
        }
        assert!((8..=12).contains(&visit), "{visit} minutes of positions");
        assert!(seconds(b.pace(1, morning)) >= 600.0, "delays go on, slowly");
        assert_eq!(b.pace(0, morning + 600.0), Pace::Closed, "not one picture at a time");
        assert_eq!(b.pace(0, morning + 4.0 * HOUR), Pace::Every(60.0));
    }
}
