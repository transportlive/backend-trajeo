//! How much each account uses, in memory. The count of the day is saved ahead,
//! by blocks: a restart may count up to `BLOCK` units too many, never too few,
//! and most requests write nothing.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use super::model::Usage;
use crate::core::config::Config;
use crate::core::time::Day;

const BLOCK: u32 = 100;
/// An account silent for this long leaves the memory.
const IDLE: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug)]
pub struct Quota {
    pub per_minute: u32,
    pub per_day: u32,
    /// For all the accounts together.
    pub global: u32,
}

impl From<&Config> for Quota {
    fn from(config: &Config) -> Self {
        Self {
            per_minute: config.api_units_per_minute,
            per_day: config.api_units_per_day,
            global: config.api_global_units_per_minute,
        }
    }
}

/// Holds a minute of units, and fills up without pause.
#[derive(Clone, Copy)]
struct Bucket {
    left: f64,
    at: Instant,
}

impl Bucket {
    fn fill(&mut self, size: u32, now: Instant) {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f64();
        self.left = (self.left + elapsed * f64::from(size) / 60.0).min(f64::from(size));
        self.at = self.at.max(now);
    }

    /// Seconds until it holds this much.
    fn wait(&self, size: u32, wanted: f64) -> u64 {
        ((wanted - self.left).max(0.0) * 60.0 / f64::from(size)).ceil() as u64
    }
}

struct Account {
    bucket: Bucket,
    usage: Usage,
    /// The count in the database, never below the one here.
    saved: u32,
}

/// Which limit is reached, with the seconds to wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Minute(u64),
    /// Until midnight.
    Day,
    /// All the accounts together ask for too much.
    Everyone(u64),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// First request of this account: its count must be read, then `open` called.
    Unknown,
    Refused(Refusal),
    /// With the count to save before going on, if any.
    Spent(Option<Usage>),
}

/// What is left to an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    pub minute_left: u32,
    /// Seconds until the allowance of the minute is whole again.
    pub minute_reset: u64,
    pub used_today: u32,
}

#[derive(Default)]
struct State {
    everyone: Option<Bucket>,
    accounts: HashMap<String, Account>,
}

pub struct Meter {
    state: Mutex<State>,
    /// Costly requests made with tokens run one at a time.
    pub heavy: Semaphore,
}

impl Default for Meter {
    fn default() -> Self {
        Self { state: Mutex::default(), heavy: Semaphore::new(1) }
    }
}

impl Meter {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Follows an account, from what the database knows of it.
    pub fn open(&self, quota: Quota, user: &str, known: Option<Usage>, day: Day, now: Instant) {
        let usage = known.filter(|u| u.day == day).unwrap_or(Usage { day, used: 0 });
        let bucket = Bucket { left: f64::from(quota.per_minute), at: now };
        let account = Account { bucket, usage, saved: usage.used };
        self.lock().accounts.entry(user.to_owned()).or_insert(account);
    }

    /// Takes everything or nothing.
    pub fn spend(&self, quota: Quota, user: &str, units: u32, day: Day, now: Instant) -> Outcome {
        let mut state = self.lock();
        let State { everyone, accounts } = &mut *state;
        let Some(account) = accounts.get_mut(user) else { return Outcome::Unknown };
        if account.usage.day != day {
            account.usage = Usage { day, used: 0 };
            account.saved = 0;
        }
        account.bucket.fill(quota.per_minute, now);
        let wanted = f64::from(units);
        if account.usage.used.saturating_add(units) > quota.per_day {
            return Outcome::Refused(Refusal::Day);
        }
        if account.bucket.left < wanted {
            let wait = account.bucket.wait(quota.per_minute, wanted).max(1);
            return Outcome::Refused(Refusal::Minute(wait));
        }
        let everyone = everyone.get_or_insert(Bucket { left: f64::from(quota.global), at: now });
        everyone.fill(quota.global, now);
        if everyone.left < wanted {
            let wait = everyone.wait(quota.global, wanted).max(1);
            return Outcome::Refused(Refusal::Everyone(wait));
        }
        everyone.left -= wanted;
        account.bucket.left -= wanted;
        account.usage.used += units;
        if account.usage.used <= account.saved {
            return Outcome::Spent(None);
        }
        account.saved = account.usage.used + BLOCK;
        Outcome::Spent(Some(Usage { day, used: account.saved }))
    }

    /// Gives back what a request that was not served had taken.
    pub fn refund(&self, user: &str, units: u32) {
        let mut state = self.lock();
        if let Some(account) = state.accounts.get_mut(user) {
            account.bucket.left += f64::from(units);
            account.usage.used = account.usage.used.saturating_sub(units);
        }
        if let Some(everyone) = &mut state.everyone {
            everyone.left += f64::from(units);
        }
    }

    pub fn standing(&self, quota: Quota, user: &str, day: Day, now: Instant) -> Option<Standing> {
        let mut state = self.lock();
        let account = state.accounts.get_mut(user)?;
        account.bucket.fill(quota.per_minute, now);
        Some(Standing {
            minute_left: account.bucket.left as u32,
            minute_reset: account.bucket.wait(quota.per_minute, f64::from(quota.per_minute)),
            used_today: if account.usage.day == day { account.usage.used } else { 0 },
        })
    }

    /// Forgets the silent accounts, or all of them; returns their exact counts,
    /// each with the one that the database holds.
    pub fn close(&self, all: bool, now: Instant) -> Vec<(String, Usage, u32)> {
        let is_done = |a: &Account| all || now.saturating_duration_since(a.bucket.at) >= IDLE;
        let mut state = self.lock();
        let closed = state.accounts.extract_if(|_, account| is_done(account));
        closed.map(|(user, a)| (user, a.usage, a.saved)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUOTA: Quota = Quota { per_minute: 60, per_day: 200, global: 100 };

    fn meter(users: &[&str], now: Instant) -> Meter {
        let meter = Meter::default();
        users.iter().for_each(|user| meter.open(QUOTA, user, None, 1, now));
        meter
    }

    #[test]
    fn a_minute_then_one_unit_a_second() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let meter = meter(&["a"], start);
        assert_eq!(meter.spend(QUOTA, "b", 1, 1, start), Outcome::Unknown);
        for _ in 0..6 {
            assert!(matches!(meter.spend(QUOTA, "a", 10, 1, start), Outcome::Spent(_)));
        }
        let refused = |seconds| Outcome::Refused(Refusal::Minute(seconds));
        assert_eq!(meter.spend(QUOTA, "a", 10, 1, start), refused(10));
        assert_eq!(meter.spend(QUOTA, "a", 10, 1, after(4)), refused(6));
        assert_eq!(meter.spend(QUOTA, "a", 4, 1, after(4)), Outcome::Spent(None));
        let standing = meter.standing(QUOTA, "a", 1, after(4)).unwrap();
        assert_eq!((standing.minute_left, standing.minute_reset, standing.used_today), (0, 60, 64));
    }

    #[test]
    fn the_day_ends_at_midnight_and_nothing_is_taken_by_a_refusal() {
        let start = Instant::now();
        let meter = meter(&["a"], start);
        let known = Some(Usage { day: 1, used: 195 });
        meter.open(QUOTA, "b", known, 1, start);
        assert_eq!(meter.spend(QUOTA, "b", 10, 1, start), Outcome::Refused(Refusal::Day));
        assert!(matches!(meter.spend(QUOTA, "b", 5, 1, start), Outcome::Spent(Some(_))));
        assert_eq!(meter.spend(QUOTA, "b", 1, 1, start), Outcome::Refused(Refusal::Day));
        assert!(matches!(meter.spend(QUOTA, "b", 10, 2, start), Outcome::Spent(Some(_))));
        meter.open(QUOTA, "c", Some(Usage { day: 0, used: 200 }), 1, start);
        assert!(matches!(meter.spend(QUOTA, "c", 1, 1, start), Outcome::Spent(Some(_))));
    }

    #[test]
    fn everyone_together_has_a_ceiling() {
        let start = Instant::now();
        let meter = meter(&["a", "b"], start);
        assert!(matches!(meter.spend(QUOTA, "a", 60, 1, start), Outcome::Spent(_)));
        let refused = meter.spend(QUOTA, "b", 60, 1, start);
        assert_eq!(refused, Outcome::Refused(Refusal::Everyone(12)));
        assert_eq!(meter.standing(QUOTA, "b", 1, start).unwrap().minute_left, 60, "not charged");
        meter.refund("a", 60);
        assert!(matches!(meter.spend(QUOTA, "b", 60, 1, start), Outcome::Spent(_)));
    }

    #[test]
    fn few_requests_are_saved_and_none_is_forgotten() {
        let start = Instant::now();
        let quota = Quota { per_minute: 10_000, per_day: 10_000, global: 10_000 };
        let meter = Meter::default();
        meter.open(quota, "a", None, 1, start);
        let (mut saves, mut saved) = (0, 0);
        for used in 1..=1_000 {
            let Outcome::Spent(save) = meter.spend(quota, "a", 1, 1, start) else { panic!() };
            if let Some(usage) = save {
                (saves, saved) = (saves + 1, usage.used);
            }
            assert!(saved >= used && saved <= used + BLOCK);
        }
        assert_eq!(saves, 10);
        assert!(meter.close(false, start).is_empty());
        let closed = meter.close(false, start + IDLE);
        assert_eq!(closed, [("a".to_owned(), Usage { day: 1, used: 1_000 }, saved)]);
        assert_eq!(meter.spend(quota, "a", 1, 1, start), Outcome::Unknown);
    }
}
