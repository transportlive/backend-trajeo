//! The last answers, ready to be sent again: most people look at the same page.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

/// Each one takes a few kilobytes.
const KEPT: usize = 32;

#[derive(Default)]
pub struct Answers(Mutex<VecDeque<(String, Arc<Vec<u8>>)>>);

impl Answers {
    /// `tag` changes with the question and with the data behind the answer.
    pub fn get(&self, tag: &str) -> Option<Arc<Vec<u8>>> {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let at = known.iter().position(|(t, _)| t == tag)?;
        let found = known.remove(at)?;
        let body = found.1.clone();
        known.push_front(found);
        Some(body)
    }

    pub fn put(&self, tag: String, body: Arc<Vec<u8>>) {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.push_front((tag, body));
        known.truncate(KEPT);
    }

    pub fn clear(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}
