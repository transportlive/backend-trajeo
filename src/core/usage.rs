//! How much the service is used: totals, and nothing about who.

use std::sync::atomic::{AtomicU64, Ordering};

/// Counted since they were last taken.
#[derive(Default)]
pub struct Counters {
    requests: AtomicU64,
    errors: AtomicU64,
}

impl Counters {
    pub fn add(&self, is_error: bool) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        self.errors.fetch_add(u64::from(is_error), Ordering::Relaxed);
    }

    /// Requests, and those that failed on our side. They start again from zero.
    pub fn take(&self) -> (u64, u64) {
        (self.requests.swap(0, Ordering::Relaxed), self.errors.swap(0, Ordering::Relaxed))
    }

    /// Puts back what could not be saved.
    pub fn give_back(&self, (requests, errors): (u64, u64)) {
        self.requests.fetch_add(requests, Ordering::Relaxed);
        self.errors.fetch_add(errors, Ordering::Relaxed);
    }
}
