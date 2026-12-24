//! Trips that run on a given service day, grouped by pattern.

use std::sync::{Arc, Mutex};

use super::Timetable;
use crate::core::time::Day;

pub struct DayTrips {
    ends: Vec<u32>,
    trips: Vec<u32>,
    /// Longest trip of each pattern, in seconds.
    longest: Vec<u32>,
}

impl DayTrips {
    fn build(timetable: &Timetable, day: Day) -> Self {
        let mut ends = Vec::with_capacity(timetable.patterns.len());
        let mut longest = Vec::with_capacity(timetable.patterns.len());
        let mut trips = Vec::new();
        for pattern in &timetable.patterns {
            let first = trips.len();
            trips.extend(pattern.trips().filter(|&t| timetable.trip_runs_on(t, day)));
            ends.push(trips.len() as u32);
            let last_stop = pattern.stop_count - 1;
            let duration =
                |&t: &u32| timetable.departure(t, last_stop) - timetable.trips[t as usize].start;
            longest.push(trips[first..].iter().map(duration).max().unwrap_or(0));
        }
        trips.shrink_to_fit();
        Self { ends, trips, longest }
    }

    /// Running trips of a pattern, by scheduled start.
    pub fn of(&self, pattern: u32) -> &[u32] {
        let pattern = pattern as usize;
        let start = if pattern == 0 { 0 } else { self.ends[pattern - 1] };
        &self.trips[start as usize..self.ends[pattern] as usize]
    }

    /// No trip of the pattern lasts longer on this day.
    pub fn longest(&self, pattern: u32) -> i32 {
        self.longest[pattern as usize] as i32
    }

    pub fn len(&self) -> usize {
        self.trips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.trips.is_empty()
    }
}

/// Yesterday, today and tomorrow serve almost every request; the other days are
/// computed on demand (a few milliseconds) and evicted first in, first out.
const CACHED_DAYS: usize = 5;

#[derive(Default)]
pub struct DayCache(Mutex<Vec<(Day, Arc<DayTrips>)>>);

impl DayCache {
    pub fn get(&self, timetable: &Timetable, day: Day) -> Arc<DayTrips> {
        let mut cache = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, trips)) = cache.iter().find(|(d, _)| *d == day) {
            return trips.clone();
        }
        let trips = Arc::new(DayTrips::build(timetable, day));
        if cache.len() == CACHED_DAYS {
            cache.remove(0);
        }
        cache.push((day, trips.clone()));
        trips
    }
}
