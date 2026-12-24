//! Public vehicle handles: random, one per `(trip, service day)`, forgotten
//! after the service day. They cannot link a vehicle from one day to the next.

use std::collections::{HashMap, HashSet};

use crate::time::Day;

#[derive(Default)]
pub struct Handles {
    by_trip: HashMap<(String, Day), u32>,
    used: HashSet<u32>,
}

impl Handles {
    pub fn get(&mut self, trip_id: &str, day: Day) -> u32 {
        let key = (trip_id.to_owned(), day);
        if let Some(&handle) = self.by_trip.get(&key) {
            return handle;
        }
        let handle = loop {
            let candidate = crate::random::random_u32();
            if candidate != 0 && self.used.insert(candidate) {
                break candidate;
            }
        };
        self.by_trip.insert(key, handle);
        handle
    }

    pub fn forget_before(&mut self, day: Day) {
        let used = &mut self.used;
        self.by_trip.retain(|(_, d), handle| {
            let keep = *d >= day;
            if !keep {
                used.remove(handle);
            }
            keep
        });
    }

    pub fn len(&self) -> usize {
        self.by_trip.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_trip.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_handle_per_trip_and_day() {
        let mut handles = Handles::default();
        let first = handles.get("7-A", 100);
        assert_eq!(first, handles.get("7-A", 100));
        assert_ne!(first, handles.get("7-A", 101));
        assert_ne!(first, handles.get("8-A", 100));
        handles.forget_before(101);
        assert_eq!(handles.len(), 1);
    }
}
