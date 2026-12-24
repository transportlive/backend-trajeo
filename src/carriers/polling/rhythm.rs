//! When does a feed change? Asked just after each publication, it is fresher for
//! fewer requests than when it is asked blindly. Times are seconds.

use std::collections::VecDeque;

/// Steps kept to know the usual one.
const STEPS: usize = 8;
/// Steps needed before a publication is expected.
const ENOUGH: usize = 3;
/// Once in so many publications, a request between two of them: the source may
/// have become faster, which the usual requests cannot see.
const PROBE_EVERY: u32 = 20;
/// Longest wait between two attempts for a publication that does not come.
const LONGEST_RETRY: f64 = 60.0;
/// After an attempt that came too early, the next ones come this much later.
const LATER: f64 = 1.0;
/// After one that found something at once, this much earlier.
const EARLIER: f64 = 0.1;

pub(super) struct Rhythm {
    /// The feed says when it was made.
    dated: bool,
    /// Last publication: its date, or when it was found.
    pub(super) stamp: f64,
    /// The moment of that publication is known closely.
    is_exact: bool,
    steps: VecDeque<f64>,
    /// From the date of a publication to the moment it can be read. The clocks of
    /// both sides are in it, so it may be negative.
    lag: f64,
    /// Attempts since the last publication that found nothing new.
    pub(super) misses: u32,
    missed_at: f64,
    /// Attempts now come close to the publications.
    is_tuned: bool,
    since_probe: u32,
    is_probe: bool,
}

impl Rhythm {
    pub(super) fn new(dated: bool) -> Self {
        Self {
            dated,
            stamp: 0.0,
            is_exact: false,
            steps: VecDeque::with_capacity(STEPS),
            lag: f64::MAX,
            misses: 0,
            missed_at: 0.0,
            is_tuned: false,
            since_probe: 0,
            is_probe: false,
        }
    }

    /// Seconds between two publications, once known.
    pub(super) fn period(&self) -> Option<f64> {
        if self.steps.len() < ENOUGH {
            return None;
        }
        // A missed publication makes a step of two: only the short ones count.
        let least = self.steps.iter().copied().fold(f64::MAX, f64::min);
        let usual = self.steps.iter().filter(|s| **s < least * 1.5);
        let (sum, count) = usual.fold((0.0, 0.0), |(sum, count), s| (sum + s, count + 1.0));
        Some(sum / count)
    }

    /// Something new was read at `at`. `is_close` = the request before was recent
    /// enough for no publication to be skipped. `pace` = the shortest wait between
    /// two requests.
    pub(super) fn found(&mut self, at: f64, stamp: Option<f64>, is_close: bool, pace: f64) {
        // Without a date, it came between the last attempt and this one.
        let guess = if self.misses > 0 { (self.missed_at + LATER).min(at) } else { at };
        let stamp = stamp.filter(|_| self.dated).unwrap_or(guess);
        let step = stamp - self.stamp;
        let is_faster = self.period().is_some_and(|p| step < p * 0.8);
        // Found after a long pause without a date, it may be from any moment of it.
        let was_exact = self.is_exact;
        self.is_exact = self.dated || self.misses > 0 || was_exact && is_close;
        let is_step = was_exact && self.is_exact && step > 0.0;
        if is_step && (is_close || is_faster) {
            if self.steps.len() == STEPS {
                self.steps.pop_front();
            }
            self.steps.push_back(step);
        }
        self.stamp = stamp;
        if self.misses > 0 {
            self.is_tuned = true;
            self.lag = if self.dated { self.missed_at + LATER - stamp } else { 0.0 };
        } else if !self.is_probe {
            // There at once: perhaps for some time. A little earlier next time, by
            // small steps, because an attempt too early costs a whole wait.
            let earlier = if self.is_tuned { EARLIER } else { (pace / 4.0).max(EARLIER) };
            self.lag = if self.dated { self.lag.min(at - stamp) - earlier } else { -earlier };
        }
        self.since_probe = if self.is_probe { 0 } else { self.since_probe + 1 };
        (self.misses, self.is_probe) = (0, false);
    }

    /// The same as before.
    pub(super) fn missed(&mut self, at: f64) {
        if std::mem::take(&mut self.is_probe) {
            self.since_probe = 0;
        } else {
            self.misses += 1;
            self.missed_at = at;
        }
    }

    /// When to ask, not before `from`: just after the next publication.
    pub(super) fn next(&self, from: f64) -> f64 {
        let Some(period) = self.period() else { return from };
        let first = self.stamp + self.lag;
        let count = ((from - first) / period).ceil().max(1.0);
        // From far away the phase is lost, and only a wait would be left.
        if count > 40.0 { from } else { first + count * period }
    }

    /// Between two publications, now and then.
    pub(super) fn probe(&mut self, pace: f64) -> Option<f64> {
        let period = self.period().filter(|p| *p > pace * 2.0)?;
        self.is_probe = self.misses == 0 && self.since_probe >= PROBE_EVERY;
        self.is_probe.then_some(self.stamp + self.lag + period / 2.0)
    }

    /// Wait after an attempt that found nothing: at the pace while the publication
    /// is due, then longer and longer, because the source has stopped.
    pub(super) fn retry(&self, pace: f64, usual: f64) -> f64 {
        let due = (self.period().unwrap_or(usual * 2.0) / pace).ceil().max(3.0) as u32;
        let late = self.misses.saturating_sub(due).min(6);
        (pace * f64::from(1 << late)).min(LONGEST_RETRY.max(pace))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Follows a source that publishes every `period(time)` seconds, readable two
    /// seconds later. Returns the requests, and the mean wait after a publication.
    fn follow(
        dated: bool,
        pace: f64,
        period: impl Fn(f64) -> f64,
        from: f64,
        to: f64,
    ) -> (u32, f64) {
        let mut rhythm = Rhythm::new(dated);
        let (mut last, mut seen, mut published, mut next) = (0.0, 0.0, 1_000.0, 1_000.0);
        let mut now: f64 = 1_000.5;
        let (mut requests, mut waits) = (0, Vec::new());
        while now < to {
            while next + 2.0 <= now {
                published = next;
                next += period(next);
            }
            let counted = now >= from;
            requests += u32::from(counted);
            if published > seen {
                seen = published;
                let is_close = now - last < rhythm.period().unwrap_or(20.0) * 1.5;
                rhythm.found(now, Some(published), is_close, pace);
                if counted {
                    waits.push(now - published - 2.0);
                }
            } else {
                rhythm.missed(now);
            }
            last = now;
            now = if rhythm.misses > 0 {
                now + rhythm.retry(pace, 20.0)
            } else {
                let next = rhythm.next(now + pace);
                rhythm.probe(pace).unwrap_or(next).max(now + pace)
            };
        }
        (requests, waits.iter().sum::<f64>() / waits.len().max(1) as f64)
    }

    #[test]
    fn a_steady_source_is_read_just_after_it_publishes() {
        for (pace, late) in [(1.0, 1.0), (5.0, 1.5)] {
            // 5,000 seconds: 325 publications.
            let (requests, wait) = follow(true, pace, |_| 15.4, 2_000.0, 7_000.0);
            assert!((325..=440).contains(&requests), "{pace}: {requests}");
            assert!(wait < late, "{pace}: {wait}");
        }
        // A source without dates is followed too, a little less well.
        let (requests, wait) = follow(false, 5.0, |_| 20.0, 2_000.0, 7_000.0);
        assert!((250..=400).contains(&requests) && wait < 5.0, "{requests} {wait}");
    }

    #[test]
    fn a_source_that_changes_its_rhythm_is_followed() {
        for (before, after) in [(15.0, 30.0), (30.0, 15.0), (15.0, 40.0), (40.0, 15.0)] {
            let period = move |time: f64| if time < 3_000.0 { before } else { after };
            let (requests, wait) = follow(true, 5.0, period, 4_500.0, 7_500.0);
            let publications = 3_000.0 / after;
            assert!(f64::from(requests) < publications * 1.6, "{before} {after}: {requests}");
            assert!(wait < 2.5, "{before} {after}: {wait}");
        }
    }

    /// Seen on the imitated STIB: a slow turn, then a fast one, looked like a source
    /// that publishes twice as often.
    #[test]
    fn a_long_pause_teaches_nothing_about_a_source_without_dates() {
        let mut rhythm = Rhythm::new(false);
        // Changes at 0, 20, 40... Read at 69, then every five seconds.
        rhythm.found(69.0, None, false, 5.0);
        rhythm.missed(74.0);
        rhythm.missed(79.0);
        for change in [80.0, 100.0, 120.0, 140.0, 160.0] {
            rhythm.found(change + 4.0, None, true, 5.0);
            [9.0, 14.0, 19.0].iter().for_each(|after| rhythm.missed(change + after));
        }
        assert_eq!(rhythm.period(), Some(20.0));
    }

    #[test]
    fn a_source_that_stops_is_asked_less_and_less() {
        let period = |time: f64| if time < 3_000.0 { 15.0 } else { 1e9 };
        let (requests, _) = follow(true, 1.0, period, 3_100.0, 6_700.0);
        assert!(requests <= 62, "one a minute: {requests}");
    }
}
