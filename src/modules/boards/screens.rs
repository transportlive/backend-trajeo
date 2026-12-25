//! What the screens share: the last answers, and which of them are on.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::value::RawValue;
use tokio::sync::OnceCell;

/// A screen that has not asked for this long is off. They ask every 15 seconds.
const SILENCE: i64 = 60;
/// Answers kept; each takes some kilobytes.
const MOST: usize = 1_000;

/// When each board was last asked for by a screen, in memory only.
#[derive(Default)]
pub struct Displays(Mutex<HashMap<String, i64>>);

impl Displays {
    fn seen(&self) -> MutexGuard<'_, HashMap<String, i64>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn note(&self, board: &str, now: i64) {
        let mut seen = self.seen();
        if let Some(at) = seen.get_mut(board) {
            *at = now;
            return;
        }
        // A new one now and then: the moment to forget those that are off.
        seen.retain(|_, at| now - *at <= SILENCE);
        seen.insert(board.to_owned(), now);
    }

    pub fn is_on(&self, board: &str, now: i64) -> bool {
        self.seen().get(board).is_some_and(|at| now - *at <= SILENCE)
    }

    pub fn count(&self, now: i64) -> usize {
        self.seen().values().filter(|at| now - **at <= SILENCE).count()
    }
}

type Answer = Arc<OnceCell<Arc<RawValue>>>;

/// Work done once for all the screens that ask the same thing: those that come
/// while it is being done wait for it.
#[derive(Default)]
pub struct Shared(Mutex<HashMap<String, (Instant, Answer)>>);

impl Shared {
    /// The place of the answer to a question, new when the last one is too old.
    pub fn place(&self, question: &str, fresh_for: Duration) -> Answer {
        let now = Instant::now();
        let mut known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((until, answer)) = known.get(question)
            && *until > now
        {
            return answer.clone();
        }
        if known.len() >= MOST {
            known.retain(|_, (until, _)| *until > now);
        }
        if known.len() >= MOST {
            // Everything is recent: the screens that hold an answer keep it.
            known.clear();
        }
        let answer = Answer::default();
        known.insert(question.to_owned(), (now + fresh_for, answer.clone()));
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_that_is_off_is_forgotten() {
        let displays = Displays::default();
        displays.note("a", 100);
        displays.note("b", 150);
        assert_eq!((displays.count(150), displays.count(161)), (2, 1));
        assert!(displays.is_on("b", 210) && !displays.is_on("a", 161));
        displays.note("c", 500);
        assert_eq!(displays.seen().len(), 1);
    }

    #[test]
    fn a_question_has_one_place_while_it_is_fresh() {
        let shared = Shared::default();
        let long = Duration::from_secs(60);
        let first = shared.place("a", long);
        assert!(Arc::ptr_eq(&first, &shared.place("a", long)));
        assert!(!Arc::ptr_eq(&first, &shared.place("b", long)));
        let short = shared.place("c", Duration::ZERO);
        assert!(!Arc::ptr_eq(&short, &shared.place("c", Duration::ZERO)));
        for i in 0..5_000 {
            shared.place(&i.to_string(), long);
        }
        assert!(shared.0.lock().unwrap().len() <= MOST);
    }
}
