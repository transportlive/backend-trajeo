//! The last answers, ready to be sent again: most people look at the same page.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

pub struct Answers<T> {
    known: Mutex<VecDeque<(String, Arc<T>)>>,
    /// Beyond, the one not asked for the longest leaves.
    most: usize,
}

impl<T> Answers<T> {
    pub fn new(most: usize) -> Self {
        Self { known: Mutex::default(), most }
    }

    /// `tag` changes with the question and with the data behind the answer.
    pub fn get(&self, tag: &str) -> Option<Arc<T>> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let at = known.iter().position(|(t, _)| t == tag)?;
        let found = known.remove(at)?;
        let body = found.1.clone();
        known.push_front(found);
        Some(body)
    }

    pub fn put(&self, tag: String, body: Arc<T>) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.push_front((tag, body));
        known.truncate(self.most);
    }

    pub fn clear(&self) {
        self.known.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}
