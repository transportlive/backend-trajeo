//! Public vehicle handles: random, one per `(trip, service day)`, forgotten some
//! time after the vehicle. They cannot link a vehicle from one day to the next.

use std::collections::{HashMap, HashSet};

use crate::core::time::Day;

/// A vehicle that comes back after a longer absence is a new one.
const KEEP_SECONDS: i64 = 3_600;
/// Many times the vehicles of the country. An operator whose trip ids change at
/// each reading reaches it, and only loses the handles of what is gone.
const MOST: usize = 60_000;

struct Entry {
    handle: u32,
    seen: i64,
}

#[derive(Default)]
pub struct Handles {
    by_trip: HashMap<(String, Day), Entry>,
    used: HashSet<u32>,
}

impl Handles {
    pub fn get(&mut self, trip_id: &str, day: Day, now: i64) -> u32 {
        let key = (trip_id.to_owned(), day);
        if let Some(entry) = self.by_trip.get_mut(&key) {
            entry.seen = now;
            return entry.handle;
        }
        let handle = loop {
            let candidate = crate::core::random::random_u32();
            if candidate != 0 && self.used.insert(candidate) {
                break candidate;
            }
        };
        self.by_trip.insert(key, Entry { handle, seen: now });
        handle
    }

    /// To be called after each refresh: what was seen in this one stays.
    pub fn forget(&mut self, now: i64) {
        self.keep_since(now - KEEP_SECONDS);
        if self.by_trip.len() > MOST {
            let mut seen: Vec<i64> = self.by_trip.values().map(|entry| entry.seen).collect();
            seen.sort_unstable_by_key(|seen| std::cmp::Reverse(*seen));
            // The oldest of those that fit may share its time with some that do not.
            self.keep_since((seen[MOST / 2] + 1).min(now));
        }
    }

    fn keep_since(&mut self, oldest: i64) {
        let used = &mut self.used;
        self.by_trip.retain(|_, entry| {
            let keep = entry.seen >= oldest;
            if !keep {
                used.remove(&entry.handle);
            }
            keep
        });
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.by_trip.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_handle_per_trip_and_day() {
        let mut handles = Handles::default();
        let first = handles.get("7-A", 100, 0);
        assert_eq!(first, handles.get("7-A", 100, 3_000));
        assert_ne!(first, handles.get("7-A", 101, 3_000));
        assert_ne!(first, handles.get("8-A", 100, 0));
        handles.forget(3_601);
        assert_eq!(handles.len(), 2, "8-A was not seen for an hour");
        assert_eq!(first, handles.get("7-A", 100, 3_601));
    }

    #[test]
    fn ids_that_always_change_do_not_fill_the_memory() {
        let mut handles = Handles::default();
        let mut stable = Vec::new();
        for turn in 0..20 {
            let now = turn * 20;
            stable.push(handles.get("stable", 100, now));
            for number in 0..5_000 {
                handles.get(&format!("{turn}-{number}"), 100, now);
            }
            handles.forget(now);
            assert!(handles.len() <= MOST, "{}", handles.len());
        }
        assert!(stable.iter().all(|handle| *handle == stable[0]));
        assert_eq!(handles.used.len(), handles.len());
    }
}
