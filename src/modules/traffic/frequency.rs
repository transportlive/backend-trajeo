//! How often buses pass on each section, from the timetable.

use std::collections::HashMap;

use super::sections::Span;
use crate::core::time::{Day, iso_weekday};
use crate::timetable::Timetable;
use crate::timetable::days::DayCache;

/// Trips planned within the window at the best moment of the week, for a section
/// to be kept: below, it would never have a state.
pub const LEAST_TRIPS: u8 = 3;
/// Two slots make the window of `judge`, 20 minutes.
const SLOT_SECONDS: u32 = 600;
/// A service day has trips until the next morning.
pub const SLOTS: usize = 30 * 6;

/// The day with most trips for each day of the week.
pub fn typical_days(t: &Timetable) -> Vec<Day> {
    let mut best = [(0usize, 0); 7];
    for day in t.base_day..t.base_day + t.day_count as i32 {
        let count = (0..t.trips.len() as u32).filter(|&trip| t.trip_runs_on(trip, day)).count();
        let slot = &mut best[usize::from(iso_weekday(day)) - 1];
        if count > slot.0 {
            *slot = (count, day);
        }
    }
    best.into_iter().filter(|(count, _)| *count > 0).map(|(_, day)| day).collect()
}

/// Trips that pass on each section in each slot of a day: `SLOTS` figures for
/// each section.
pub fn passes(
    t: &Timetable,
    wanted: &[bool],
    by_shape: &HashMap<u32, Vec<Span>>,
    sections: usize,
    day: Day,
) -> Vec<u8> {
    let mut counts = vec![0u8; sections * SLOTS];
    let trips = DayCache::default().get(t, day);
    for (index, pattern) in t.patterns.iter().enumerate() {
        if wanted.get(t.routes[pattern.route as usize].part as usize) != Some(&true) {
            continue;
        }
        let Some(spans) = by_shape.get(&pattern.shape) else { continue };
        // The first stop after the middle of each section.
        let ahead = |span: &Span| {
            let middle = f64::midpoint(span.start(), span.end());
            (0..pattern.stop_count).find(|&p| t.along(pattern, p) >= middle)
        };
        let places: Vec<(u32, u32)> =
            spans.iter().filter_map(|span| Some((span.section, ahead(span)?))).collect();
        for &trip in trips.of(index as u32) {
            for &(section, position) in &places {
                let slot = (t.arrival(trip, position) / SLOT_SECONDS) as usize;
                if slot < SLOTS {
                    let count = &mut counts[section as usize * SLOTS + slot];
                    *count = count.saturating_add(1);
                }
            }
        }
    }
    counts
}

/// Most trips planned within 20 minutes on each section, over the week.
pub fn busiest(
    t: &Timetable,
    wanted: &[bool],
    by_shape: &HashMap<u32, Vec<Span>>,
    sections: usize,
) -> Vec<u8> {
    let mut best = vec![0u8; sections];
    for day in typical_days(t) {
        let counts = passes(t, wanted, by_shape, sections, day);
        for (best, slots) in best.iter_mut().zip(counts.as_chunks::<SLOTS>().0) {
            let most = slots.windows(2).map(|w| w[0].saturating_add(w[1])).max();
            *best = (*best).max(most.unwrap_or(0));
        }
    }
    best
}
