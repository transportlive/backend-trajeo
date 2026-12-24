//! How fast the live sockets fill the buffers of the kernel, all together.
//!
//! A refresh concerns every socket at the same moment. Those that do not read
//! would fill the memory before `pressure` has the time to act, so the frames
//! leave one after the other, at a rate it can keep up with. Readers do not
//! notice: the pace is far above what they use.

use std::time::Duration;

use tokio::sync::{Mutex, MutexGuard};
use tokio::time::{Instant, sleep_until};

/// Bytes per second when the memory is calm, high and full.
const RATES: [f64; 3] = [64e6, 8e6, 1e6];
/// Shorter waits cost more than they protect.
const AHEAD: Duration = Duration::from_millis(2);

pub struct Pace(Mutex<Instant>);

impl Default for Pace {
    fn default() -> Self {
        Self(Mutex::new(Instant::now()))
    }
}

/// The right to send one frame. The next one waits until its size is known.
pub struct Turn<'a> {
    next: MutexGuard<'a, Instant>,
    rate: f64,
}

impl Pace {
    /// First come, first served. `level` is the one of `Connections`.
    pub(super) async fn turn(&self, level: usize) -> Turn<'_> {
        let next = self.0.lock().await;
        if *next > Instant::now() + AHEAD {
            sleep_until(*next).await;
        }
        Turn { next, rate: RATES[level.min(RATES.len() - 1)] }
    }
}

impl Turn<'_> {
    pub fn charge(mut self, bytes: usize) {
        let time = Duration::from_secs_f64(bytes as f64 / self.rate);
        *self.next = (*self.next).max(Instant::now()) + time;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_leave_at_the_rate_of_the_level() {
        let pace = Pace::default();
        for (level, bytes) in [(0, 6_400_000), (1, 800_000), (2, 100_000), (9, 100_000)] {
            let start = Instant::now();
            for _ in 0..10 {
                pace.turn(level).await.charge(bytes / 10);
            }
            pace.turn(level).await.charge(0);
            assert!(start.elapsed() > Duration::from_millis(90), "level {level}");
        }
        // Time without a frame is not saved for later.
        tokio::time::sleep(Duration::from_millis(200)).await;
        pace.turn(0).await.charge(6_400_000);
        let start = Instant::now();
        pace.turn(0).await.charge(0);
        assert!(start.elapsed() > Duration::from_millis(90));
    }
}
