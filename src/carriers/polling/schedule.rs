//! When to ask one feed again. Times are seconds since 1970.

use super::super::model::FeedSpec;
use super::budget::{Budget, Need, Pace};
use super::rhythm::Rhythm;

/// Attempts for one publication of a feed that is not on the map.
const RETRIES: u32 = 3;
/// Wait between these attempts at least.
const RETRY_SECONDS: f64 = 10.0;
/// Guess for the positions, until their rhythm is known.
const USUAL_PERIOD: f64 = 15.0;
/// Requests at the full pace, whatever is left, to learn the rhythm.
const LESSONS: u32 = 70;
/// A turn this late does not delay the next one.
const LATE_SECONDS: f64 = 20.0;
/// Positions read this close to each other miss no publication.
const CLOSE_SECONDS: f64 = 10.0;
/// Nothing is due: look again after this.
const IDLE_SECONDS: f64 = 60.0;

pub(super) struct Source {
    pub(super) spec: FeedSpec,
    /// Its positions are measured: read as fast as the setting allows.
    is_live: bool,
    /// Number in the budget.
    number: usize,
    /// Shortest time between two requests.
    pace: f64,
    /// Time between two requests of a feed that is not live.
    wished: f64,
    rhythm: Rhythm,
    last: f64,
    /// The allowance gives the next request from then on.
    allowed: f64,
    /// After a failure or a refusal.
    blocked: f64,
    /// Requests that may still be used to learn the rhythm.
    lessons: u32,
    pub(super) failures: u32,
}

impl Source {
    /// `live` = the setting for the feeds with measured positions, `period` = the
    /// one of this feed alone.
    pub(super) fn new(
        spec: FeedSpec,
        is_live: bool,
        live: u32,
        period: Option<u32>,
        budget: &Budget,
    ) -> Self {
        let (pace, wished) = if is_live {
            let pace = f64::from(period.unwrap_or(live));
            (pace, pace.max(USUAL_PERIOD))
        } else {
            let wished = f64::from(period.unwrap_or(spec.period));
            (RETRY_SECONDS.min(wished), wished)
        };
        Self {
            spec,
            is_live,
            number: budget.expect(Need::new(spec.kind, is_live, wished)),
            pace,
            wished,
            rhythm: Rhythm::new(spec.dated),
            last: 0.0,
            allowed: 0.0,
            blocked: 0.0,
            lessons: LESSONS,
            failures: 0,
        }
    }

    /// When to ask, and at the earliest now.
    pub(super) fn due(&mut self, budget: &Budget, is_watched: bool, now: f64) -> f64 {
        if self.last > now + 1.0 {
            // The clock went back.
            (self.last, self.allowed, self.blocked) = (now, now, now);
        }
        if self.is_live {
            self.wished = self.rhythm.period().unwrap_or(USUAL_PERIOD).max(self.pace);
        }
        budget.set(self.number, self.wished, is_watched);
        let soonest = (self.last + self.pace).max(self.blocked);
        let at = match budget.pace(self.number, now) {
            Pace::Closed => return now + IDLE_SECONDS,
            Pace::Free if self.rhythm.misses > 0 => self.retry(),
            Pace::Free => {
                let next = self.rhythm.next(soonest);
                self.rhythm.probe(self.pace).unwrap_or(next)
            }
            Pace::Every(period) => {
                // One that was granted long ago does not make the next one wait.
                self.allowed = self.allowed.min(self.last + period);
                let is_known = self.rhythm.period().is_some();
                if self.is_live && is_watched && !is_known && self.lessons > 0 && !budget.is_tiny()
                {
                    // Some requests more at first save many later.
                    soonest
                } else if is_known && (1..=RETRIES).contains(&self.rhythm.misses) {
                    self.retry()
                } else {
                    self.rhythm.next(soonest.max(self.allowed))
                }
            }
        };
        at.max(soonest).max(now)
    }

    fn retry(&self) -> f64 {
        self.last + self.rhythm.retry(self.pace, self.wished)
    }

    /// A request leaves.
    pub(super) fn asked(&mut self, budget: &Budget, now: f64) -> bool {
        if !budget.take(self.number, now) {
            self.blocked = now + IDLE_SECONDS;
            return false;
        }
        if self.rhythm.period().is_none() {
            self.lessons = self.lessons.saturating_sub(1);
        }
        // Another attempt for the same publication is not a turn.
        if (self.rhythm.misses == 0 || self.rhythm.misses > RETRIES)
            && let Pace::Every(period) = budget.pace(self.number, now)
        {
            // The wait for a publication is given back: the average stays right.
            self.allowed = self.allowed.max(now - period.min(LATE_SECONDS)) + period;
        }
        true
    }

    /// `stamp` = its date, if it has one.
    pub(super) fn found(&mut self, at: f64, stamp: Option<f64>) {
        if stamp.is_some_and(|s| s <= self.rhythm.stamp) {
            return self.missed(at);
        }
        // Slow turns tell nothing about the rhythm of the positions.
        let usual =
            if self.is_live { (self.pace * 2.0).max(CLOSE_SECONDS) } else { self.wished * 1.5 };
        let is_close = at - self.last <= self.rhythm.period().map_or(usual, |p| p * 1.5);
        self.rhythm.found(at, stamp, is_close, self.pace);
        (self.last, self.failures) = (at, 0);
    }

    pub(super) fn missed(&mut self, at: f64) {
        self.rhythm.missed(at);
        (self.last, self.failures) = (at, 0);
    }

    /// Not before `wait` seconds.
    pub(super) fn failed(&mut self, at: f64, wait: f64) {
        self.last = at;
        self.failures += 1;
        self.blocked = at + wait;
    }

    /// The usual time between two requests, for the age of what is shown and for
    /// the apps. `None` = not asked at present.
    pub(super) fn interval(&self, budget: &Budget, now: f64) -> Option<f64> {
        match budget.pace(self.number, now) {
            Pace::Closed => None,
            Pace::Free => Some(self.wished),
            Pace::Every(period) => Some(period.max(self.wished)),
        }
    }

    /// Shortest wait before another attempt after a failure.
    pub(super) fn usual(&self) -> f64 {
        self.wished
    }
}
