//! Punctuality measured at stops, aggregated at once: no trip is kept.

use std::collections::HashMap;
use std::sync::Mutex;

use super::model::{Punctuality, PunctualityKey};
use crate::carriers::model::RawTripUpdate;
use crate::core::database::Database;
use crate::core::time::{Day, local_hour, local_minutes, local_month, service_origin};
use crate::modules::statistics::model::{Measure, is_on_time};
use crate::timetable::Timetable;

#[derive(Default)]
pub(super) struct Inner {
    /// For each carrier, the last stop sequence already counted for each running
    /// trip. Absent until its first feed after a start, which may repeat what was
    /// counted before it.
    counted: HashMap<&'static str, HashMap<(String, Day), u32>>,
    pub(super) pending: HashMap<PunctualityKey, Punctuality>,
}

#[derive(Default)]
pub struct PunctualityBook(pub(super) Mutex<Inner>);

impl PunctualityBook {
    /// Counts the passages that are new since the last call, and returns them
    /// with the cancelled ones for the statistics.
    pub fn observe(
        &self,
        carrier: &'static str,
        timetable: &Timetable,
        updates: &[RawTripUpdate],
        now: i64,
    ) -> Vec<Measure> {
        self.count(carrier, timetable, updates, now, false)
    }

    /// Also counts the first feed. For a replay, which only has one.
    pub fn observe_all(
        &self,
        carrier: &'static str,
        timetable: &Timetable,
        updates: &[RawTripUpdate],
        now: i64,
    ) {
        self.count(carrier, timetable, updates, now, true);
    }

    fn count(
        &self,
        carrier: &'static str,
        t: &Timetable,
        updates: &[RawTripUpdate],
        now: i64,
        count_first: bool,
    ) -> Vec<Measure> {
        let mut measures = Vec::new();
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let known = inner.counted.remove(carrier);
        let skip = known.is_none() && !count_first;
        let known = known.unwrap_or_default();
        let mut counted = HashMap::with_capacity(updates.len());
        for update in updates {
            let key = (update.trip_id.clone(), update.day);
            let before = known.get(&key).copied();
            let mut last = before;
            let Some(trip) = t.find_trip(&update.trip_id) else { continue };
            let pattern = t.pattern_of(trip);
            // Each trip counts once for its route: at the first measure from
            // the middle of its way on.
            let middle = pattern.stop_count / 2;
            let mut main_done =
                before.is_some_and(|s| t.position_of_sequence(pattern, s) >= Some(middle));
            let mut measure = |position: u32, delay: Option<i32>| {
                let due = service_origin(update.day) + i64::from(t.departure(trip, position));
                let main = position >= middle && !main_done;
                main_done |= main;
                Measure {
                    stop: t.text(t.stops[t.stop_at(pattern, position) as usize].id).to_owned(),
                    route: t.text(t.routes[pattern.route as usize].id).to_owned(),
                    minute: local_minutes(due),
                    delay,
                    main,
                }
            };
            if update.cancelled {
                // A cancelled passage counts when it should have taken place.
                for position in 0..pattern.stop_count {
                    let sequence =
                        u32::from(t.pattern_sequences[(pattern.first_stop + position) as usize]);
                    let due = service_origin(update.day) + i64::from(t.departure(trip, position));
                    if due > now {
                        break;
                    }
                    if before.is_none_or(|b| sequence > b) {
                        last = Some(sequence);
                        if !skip {
                            measures.push(measure(position, None));
                        }
                    }
                }
                counted.extend(last.map(|last| (key, last)));
                continue;
            }
            for seen in &update.observations {
                if seen.time > now || before.is_some_and(|b| seen.sequence <= b) {
                    continue;
                }
                last = last.max(Some(seen.sequence));
                let Some(position) = t.position_of_sequence(pattern, seen.sequence) else {
                    continue;
                };
                if skip {
                    continue;
                }
                measures.push(measure(position, Some(seen.delay)));
                let scheduled = service_origin(update.day) + i64::from(t.departure(trip, position));
                let cell = PunctualityKey {
                    month: local_month(scheduled),
                    route_id: t.text(t.routes[pattern.route as usize].id).to_owned(),
                    stop_id: t.text(t.stops[t.stop_at(pattern, position) as usize].id).to_owned(),
                    hour: local_hour(scheduled),
                };
                let value = inner.pending.entry(cell).or_default();
                value.passages += 1;
                value.delay_sum += i64::from(seen.delay);
                value.on_time += i64::from(is_on_time(seen.delay));
            }
            if let Some(last) = last {
                counted.insert(key, last);
            }
        }
        // Trips that left the feed are over.
        inner.counted.insert(carrier, counted);
        measures
    }

    /// Moves the counters to the database. Blocking.
    pub fn flush(&self, store: &Database) -> crate::core::database::Result<()> {
        let pending = std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()).pending);
        if pending.is_empty() {
            return Ok(());
        }
        let mut rows: Vec<_> = pending.into_iter().collect();
        // In the order of the table: each page is then written once.
        rows.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
        let result = store.add_punctuality(&rows);
        if result.is_err() {
            // Tried again at the next call, with what was counted meanwhile.
            let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
            for (key, lost) in rows {
                let value = inner.pending.entry(key).or_default();
                value.passages += lost.passages;
                value.delay_sum += lost.delay_sum;
                value.on_time += lost.on_time;
            }
        }
        result
    }
}
