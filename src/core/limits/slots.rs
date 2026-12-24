//! Limits on costly blocking work.

use std::sync::Arc;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::task::{JoinError, spawn_blocking};

/// A fixed number of places. The place belongs to the work, not to the request:
/// a client that hangs up does not make room while its work still runs.
pub struct Slots {
    places: Arc<Semaphore>,
    /// Work that can wait for a place; see `try_run`.
    waiting: Semaphore,
}

/// Each one holds its request in memory.
const WAITING: usize = 128;

#[expect(clippy::expect_used, reason = "nobody closes the semaphores")]
impl Slots {
    pub fn new(count: usize) -> Self {
        Self { places: Arc::new(Semaphore::new(count)), waiting: Semaphore::new(WAITING) }
    }

    /// Waits for a place, then runs `work` on a blocking thread.
    pub async fn run<T, F>(&self, work: F) -> Result<T, JoinError>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let place =
            self.places.clone().acquire_owned().await.expect("this semaphore is never closed");
        spawn_blocking(move || {
            let _place = place;
            work()
        })
        .await
    }

    /// Like `run`, for long work: gives up when no place gets free in `wait` or
    /// too many others wait already, and tells the work to stop when the client leaves.
    pub async fn try_run<T, F>(&self, wait: Duration, work: F) -> Result<Option<T>, JoinError>
    where
        T: Send + 'static,
        F: FnOnce(&AtomicBool) -> T + Send + 'static,
    {
        let place = {
            let Ok(_waiting) = self.waiting.try_acquire() else { return Ok(None) };
            let place = self.places.clone().acquire_owned();
            let Ok(place) = tokio::time::timeout(wait, place).await else { return Ok(None) };
            place
        };
        let place = place.expect("this semaphore is never closed");
        let stop = Arc::new(AtomicBool::new(false));
        let _guard = StopOnDrop(stop.clone());
        let task = spawn_blocking(move || {
            let _place = place;
            work(&stop)
        });
        task.await.map(Some)
    }
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn abandoned_work_keeps_its_place() {
        let slots = Arc::new(Slots::new(2));
        let (running, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        for _ in 0..12 {
            let (running, most) = (running.clone(), most.clone());
            let work = slots.run(move || {
                most.fetch_max(running.fetch_add(1, SeqCst) + 1, SeqCst);
                std::thread::sleep(Duration::from_millis(40));
                running.fetch_sub(1, SeqCst);
            });
            // The client leaves before the end.
            let _ = tokio::time::timeout(Duration::from_millis(5), work).await;
        }
        slots.run(|| ()).await.unwrap();
        assert_eq!(most.load(SeqCst), 2);
    }

    #[tokio::test]
    async fn long_work_stops_when_the_client_leaves() {
        let slots = Slots::new(1);
        let steps = Arc::new(AtomicUsize::new(0));
        let counter = steps.clone();
        let work = slots.try_run(Duration::from_secs(1), move |stop| {
            while !stop.load(SeqCst) && counter.fetch_add(1, SeqCst) < 5_000 {
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let _ = tokio::time::timeout(Duration::from_millis(20), work).await;
        // The place is free again long before the five seconds of the work.
        let next = slots.try_run(Duration::from_secs(2), |_| 7).await.unwrap();
        assert_eq!(next, Some(7));
        assert!(steps.load(SeqCst) < 2_000);

        let slots = Arc::new(Slots::new(1));
        let (busy, wait) = (slots.clone(), Duration::from_millis(10));
        let long = tokio::spawn(async move {
            busy.run(|| std::thread::sleep(Duration::from_millis(200))).await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(slots.try_run(wait, |_| ()).await.unwrap(), None, "no place in time");
        long.await.unwrap().unwrap();
    }
}
