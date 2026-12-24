//! Builds the immutable live state served to clients, once per refresh.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::eta::{Known, Reading, track};
use super::feeds::Feeds;
use super::frame::*;
use super::handles::Handles;
use super::model::*;
use crate::carriers::Registry;
use crate::carriers::estimate;
use crate::carriers::model::{
    Alert, FeedKind, Passage, RawTripUpdate, RawVehicle, Realtime, TripLink,
};
use crate::core::time::{Day, local_day, service_origin};
use crate::modules::reports::crowding::Board;
use crate::timetable::Timetable;
use crate::timetable::days::DayCache;
use crate::timetable::model::NONE;

/// Delays older than this do not place a vehicle on the map any more.
const ESTIMATE_MAX_AGE: i64 = HIDE_AFTER;

/// Most alerts and passages kept for a carrier; the largest feeds have 2,300 and
/// 6,400.
const MAX_ALERTS: usize = 10_000;
const MAX_PASSAGES: usize = 60_000;
/// Most passages announced for one line at one stop: the operators give a few.
const MAX_ANNOUNCED: usize = 20;
/// A vehicle dated later than this has a wrong clock.
const AHEAD_SECONDS: i64 = 300;

/// Keeps the last feeds of each carrier and turns them into a `LiveState`.
pub struct Engine {
    pub timetable: Arc<Timetable>,
    days: Arc<DayCache>,
    board: Arc<Board>,
    handles: Handles,
    feeds: Vec<Feeds>,
    trips: Arc<HashMap<(u32, Day), TripState>>,
    alerts: Arc<Vec<Arc<Alert>>>,
    passages: Arc<Passages>,
    /// The feeds changed since `trips` or `passages` were made. Several often do
    /// before a refresh, which needs them once.
    has_new_updates: bool,
    has_new_passages: bool,
    last: Arc<LiveState>,
}

fn empty_state(timetable: Arc<Timetable>, days: Arc<DayCache>) -> Arc<LiveState> {
    let empty = |kind| encode_messages(kind, 0, &[], &[]);
    Arc::new(LiveState {
        references: vec![0; timetable.parts.len()],
        timetable,
        days,
        generation: 0,
        time: 0,
        feed_time: 0,
        measured_time: 0,
        alerts_time: 0,
        feeds: Vec::new(),
        vehicles: Vec::new(),
        records: Vec::new(),
        by_trip: HashMap::new(),
        trips: Arc::default(),
        alerts: Arc::default(),
        passages: Arc::default(),
        removed: Vec::new(),
        full_snapshot: empty(FrameKind::Snapshot),
        full_delta: empty(FrameKind::Delta),
    })
}

impl Engine {
    pub fn new(timetable: Arc<Timetable>, board: Arc<Board>, carriers: &Registry) -> Self {
        let days = Arc::new(DayCache::default());
        Self {
            last: empty_state(timetable.clone(), days.clone()),
            timetable,
            days,
            board,
            handles: Handles::default(),
            feeds: carriers.iter().map(|c| Feeds::new(c.profile())).collect(),
            trips: Arc::default(),
            alerts: Arc::default(),
            passages: Arc::default(),
            has_new_updates: false,
            has_new_passages: false,
        }
    }

    pub fn state(&self) -> Arc<LiveState> {
        self.last.clone()
    }

    pub fn days(&self) -> Arc<DayCache> {
        self.days.clone()
    }

    /// Replaces the timetable. The feeds are kept as ids, so they are resolved
    /// again against the new one.
    pub fn set_timetable(&mut self, timetable: Arc<Timetable>) {
        self.timetable = timetable;
        self.days = Arc::new(DayCache::default());
        self.has_new_updates = true;
        self.has_new_passages = true;
    }

    /// # Panics
    /// For a carrier that is not in the registry given to `new`.
    #[expect(clippy::expect_used, reason = "a mistake of the program, seen at its start")]
    pub fn feeds(&mut self, carrier: &str) -> &mut Feeds {
        let found = self.feeds.iter_mut().find(|f| f.profile.id == carrier);
        found.expect("a carrier of the registry")
    }

    /// Takes in one feed of a carrier.
    pub fn apply(&mut self, carrier: &str, feed: Realtime) {
        match feed {
            Realtime::Positions(feed) => self.set_vehicles(carrier, feed.feed_time, feed.items),
            Realtime::TripUpdates(feed) => self.set_updates(carrier, feed.feed_time, feed.items),
            Realtime::WaitingTimes(feed) => self.set_passages(carrier, feed.feed_time, feed.items),
            Realtime::Alerts(feed) => self.set_alerts(carrier, feed.feed_time, feed.items),
        }
    }

    pub fn set_vehicles(&mut self, carrier: &str, time: i64, vehicles: Vec<RawVehicle>) {
        let feeds = self.feeds(carrier);
        feeds.vehicles = vehicles;
        feeds.positions_time = time;
    }

    pub fn set_alerts(&mut self, carrier: &str, time: i64, mut alerts: Vec<Alert>) {
        alerts.truncate(MAX_ALERTS);
        alerts.iter_mut().for_each(Alert::shorten);
        let feeds = self.feeds(carrier);
        feeds.alerts_time = time;
        let id = feeds.profile.id;
        let mut all: Vec<Arc<Alert>> =
            self.alerts.iter().filter(|a| a.carrier != id).cloned().collect();
        all.extend(alerts.into_iter().map(Arc::new));
        self.alerts = Arc::new(all);
    }

    pub fn set_updates(&mut self, carrier: &str, time: i64, updates: Vec<RawTripUpdate>) {
        let feeds = self.feeds(carrier);
        feeds.updates = updates;
        feeds.updates_time = time;
        self.has_new_updates = true;
    }

    pub fn set_passages(&mut self, carrier: &str, time: i64, mut passages: Vec<Passage>) {
        passages.truncate(MAX_PASSAGES);
        let feeds = self.feeds(carrier);
        feeds.passages = passages;
        feeds.passages_time = time;
        self.has_new_passages = true;
    }

    fn resolve_passages(&mut self) {
        let t = &self.timetable;
        let mut found = Passages::new();
        for passage in self.feeds.iter().flat_map(|f| &f.passages) {
            let stop = t.find_stop(&passage.stop_id).zip(t.find_route(&passage.route_id));
            if let Some(key) = stop {
                found.entry(key).or_default().push((passage.time, passage.measured));
            }
        }
        // Each question about departures compares all of them with the timetable.
        found.values_mut().for_each(|list| {
            list.sort_unstable();
            list.dedup();
            list.truncate(MAX_ANNOUNCED);
            list.shrink_to_fit();
        });
        self.passages = Arc::new(found);
    }

    fn resolve_updates(&mut self) {
        let t = &self.timetable;
        let count = self.feeds.iter().map(|f| f.updates.len()).sum();
        let mut trips: HashMap<(u32, Day), TripState> = HashMap::with_capacity(count);
        for update in self.feeds.iter().flat_map(|f| &f.updates) {
            let Some(trip) = t.find_trip(&update.trip_id) else { continue };
            let state = trip_state(t, trip, update);
            // The feed repeats some trips. A repeated trip is cancelled only if
            // every entry says so.
            trips
                .entry((trip, update.day))
                .and_modify(|old| {
                    if old.cancelled && !state.cancelled {
                        *old = state.clone();
                    }
                })
                .or_insert(state);
        }
        self.trips = Arc::new(trips);
    }

    /// A vehicle whose position is published.
    fn measured(&mut self, raw: &RawVehicle, feeds: &Feeds, now: i64) -> LiveVehicle {
        let t = &self.timetable;
        let handle = self.handles.get(&raw.trip_id, raw.day, now);
        let previous = self.last.vehicle(handle);
        let (trip, next, at_stop, delay) = match &raw.link {
            TripLink::Published => {
                let trip = t.find_trip(&raw.trip_id);
                let tracked = trip.map(|trip| {
                    let hint =
                        raw.sequence.and_then(|s| t.position_of_sequence(t.pattern_of(trip), s));
                    let reading = Reading {
                        point: raw.point,
                        time: raw.time,
                        hint,
                        stopped: raw.stopped,
                        speed_kmh: raw.speed_kmh,
                    };
                    let known = self.trips.get(&(trip, raw.day)).and_then(TripState::known);
                    track(t, trip, raw.day, &reading, known, previous.and_then(|p| p.delay))
                });
                (
                    trip,
                    tracked.map_or(0, |t| t.next),
                    tracked.map_or(raw.stopped, |t| t.at_stop),
                    tracked.and_then(|t| t.delay),
                )
            }
            // The link is ours: no delay may come out of it.
            TripLink::Guessed(id) => {
                let trip = id.as_deref().and_then(|id| t.find_trip(id));
                let next = trip.zip(raw.sequence);
                let next = next.and_then(|(trip, s)| t.position_of_sequence(t.pattern_of(trip), s));
                (trip, next.unwrap_or(0), raw.stopped, None)
            }
        };
        // A stopped bus often reports no heading: keep the last one.
        let bearing = match raw.bearing {
            Some(0) if raw.speed_kmh.unwrap_or(0) == 0 => previous.and_then(|p| p.bearing),
            bearing => bearing,
        };
        let key = (raw.trip_id.clone(), raw.day);
        LiveVehicle {
            handle,
            carrier: feeds.profile.id,
            trip: trip.unwrap_or(NONE),
            basis: match raw.link {
                TripLink::Published => Basis::Measured,
                TripLink::Guessed(_) => Basis::Unlinked,
            },
            day: raw.day,
            route: trip
                .map(|trip| t.pattern_of(trip).route)
                .or_else(|| t.find_route(&raw.route_id))
                .unwrap_or(NONE),
            lat5: raw.point.lat,
            lon5: raw.point.lon,
            bearing,
            speed_kmh: raw.speed_kmh,
            time: raw.time,
            delay,
            next,
            at_stop,
            stale: now - raw.time > feeds.stale_after,
            crowding: self.board.summary(&key, now).level,
            body: self.board.body(&key, now),
            changed: 0,
            trip_id: key.0,
        }
    }

    /// The trips of a carrier without positions that it reports as running.
    fn estimated(&mut self, feeds: &Feeds, now: i64, out: &mut Vec<LiveVehicle>) {
        let age = now - feeds.updates_time;
        if age > ESTIMATE_MAX_AGE {
            return;
        }
        let time = now - now.rem_euclid(estimate::STEP_SECONDS);
        let today = local_day(now);
        let t = &self.timetable;
        // Some trips are repeated in the feeds.
        let mut shown = HashSet::new();
        for update in &feeds.updates {
            let is_near = (today - 1..=today + 1).contains(&update.day);
            if !is_near || update.cancelled || update.observations.is_empty() {
                continue;
            }
            let Some(trip) = t.find_trip(&update.trip_id) else { continue };
            let Some(state) = self.trips.get(&(trip, update.day)) else { continue };
            if state.cancelled || state.observations.is_empty() {
                continue;
            }
            let clock = time - service_origin(update.day);
            let delay_at = |position| state.delay_at(position).unwrap_or(0);
            let Some(place) = estimate::place(t, trip, clock, delay_at) else { continue };
            if !shown.insert((trip, update.day)) {
                continue;
            }
            let key = (update.trip_id.clone(), update.day);
            out.push(LiveVehicle {
                handle: self.handles.get(&key.0, key.1, now),
                carrier: feeds.profile.id,
                trip,
                basis: Basis::Estimated,
                day: update.day,
                route: t.pattern_of(trip).route,
                lat5: place.point.lat,
                lon5: place.point.lon,
                bearing: Some(place.bearing),
                speed_kmh: None,
                time,
                delay: Some(place.delay),
                next: place.next,
                at_stop: false,
                stale: age > feeds.stale_after,
                crowding: self.board.summary(&key, now).level,
                body: self.board.body(&key, now),
                changed: 0,
                trip_id: key.0,
            });
        }
    }

    /// Computes and keeps the next state. `now` is the service clock.
    pub fn refresh(&mut self, now: i64) -> Arc<LiveState> {
        if std::mem::take(&mut self.has_new_updates) {
            self.resolve_updates();
        }
        if std::mem::take(&mut self.has_new_passages) {
            self.resolve_passages();
        }
        // Another day is a mistake, and a handle that nothing would forget.
        let today = local_day(now);
        let is_near = |day: Day| (today - 1..=today + 1).contains(&day);
        let generation = self.last.generation + 1;
        let feeds = std::mem::take(&mut self.feeds);
        let mut vehicles = Vec::with_capacity(self.last.vehicles.len() + 64);
        for feeds in &feeds {
            if feeds.profile.capabilities.measured_positions {
                let recent = feeds.vehicles.iter().filter(|v| {
                    (-AHEAD_SECONDS..=feeds.drop_after).contains(&(now - v.time)) && is_near(v.day)
                });
                for raw in recent {
                    vehicles.push(self.measured(raw, feeds, now));
                }
            } else {
                self.estimated(feeds, now, &mut vehicles);
            }
        }
        self.feeds = feeds;
        vehicles.sort_unstable_by_key(|v| v.handle);
        vehicles.dedup_by_key(|v| v.handle);

        let records: Vec<Record> = vehicles.iter().map(|v| v.record().encode()).collect();
        for (vehicle, record) in vehicles.iter_mut().zip(&records) {
            let before = self.last.vehicles.binary_search_by_key(&vehicle.handle, |v| v.handle);
            vehicle.changed = match before {
                Ok(i) if self.last.records[i] == *record => self.last.vehicles[i].changed,
                _ => generation,
            };
        }
        let removed: Vec<u32> = self
            .last
            .vehicles
            .iter()
            .map(|v| v.handle)
            .filter(|h| vehicles.binary_search_by_key(h, |v| v.handle).is_err())
            .collect();
        let changed: Vec<&Record> = vehicles
            .iter()
            .zip(&records)
            .filter(|(v, _)| v.changed == generation)
            .map(|(_, r)| r)
            .collect();
        let feed_time = self.feeds.iter().map(Feeds::vehicles_time).max().unwrap_or(0);
        let full_delta = encode_messages(FrameKind::Delta, feed_time, &changed, &removed);
        let full_snapshot = encode_messages(
            FrameKind::Snapshot,
            feed_time,
            &records.iter().collect::<Vec<_>>(),
            &[],
        );
        let by_trip = vehicles
            .iter()
            .enumerate()
            .filter(|(_, v)| v.trip != NONE && v.basis != Basis::Unlinked)
            .map(|(i, v)| ((v.trip, v.day), i as u32))
            .collect();
        let t = self.timetable.clone();
        let reference = |carrier: &str| {
            let feeds = self.feeds.iter().find(|f| f.profile.id == carrier);
            feeds.map_or(now, |f| f.reference(now))
        };

        // Old announcements would hide what the timetable says.
        let has_passages = self
            .feeds
            .iter()
            .flat_map(Feeds::statuses)
            .any(|s| s.kind == FeedKind::WaitingTimes && s.is_fresh(now));
        self.handles.forget(now);
        self.last = Arc::new(LiveState {
            references: t.parts.iter().map(|p| reference(t.text(p.id))).collect(),
            timetable: t,
            days: self.days.clone(),
            generation,
            time: now,
            feed_time,
            measured_time: self.feeds.iter().map(|f| f.positions_time).max().unwrap_or(0),
            alerts_time: self.feeds.iter().map(|f| f.alerts_time).max().unwrap_or(0),
            feeds: self.feeds.iter().flat_map(Feeds::statuses).collect(),
            vehicles,
            records,
            by_trip,
            trips: self.trips.clone(),
            alerts: self.alerts.clone(),
            passages: if has_passages { self.passages.clone() } else { Arc::default() },
            removed,
            full_snapshot,
            full_delta,
        });
        self.last.clone()
    }
}

/// What an update says, by stop position instead of stop sequence.
fn trip_state(t: &Timetable, trip: u32, update: &RawTripUpdate) -> TripState {
    let pattern = t.pattern_of(trip);
    let position = |sequence| t.position_of_sequence(pattern, sequence);
    let mut observations: Vec<Known> = update
        .observations
        .iter()
        .filter_map(|o| {
            Some(Known { position: position(o.sequence)?, delay: o.delay, time: o.time })
        })
        .collect();
    observations.sort_by_key(|k| k.position);
    observations.dedup_by_key(|k| k.position);
    observations.shrink_to_fit();
    let mut skipped: Vec<u32> = update.skipped.iter().filter_map(|&s| position(s)).collect();
    skipped.sort_unstable();
    // Only the stops that differ from the timetable: another platform.
    let moved = update.stops.iter().filter_map(|(sequence, id)| {
        let position = position(*sequence)?;
        let (planned, found) = (t.stop_at(pattern, position), t.find_stop(id)?);
        let parent = |stop: u32| t.stops[stop as usize].parent;
        let same_station = parent(planned) != NONE && parent(planned) == parent(found);
        (found != planned && same_station).then_some((position, found))
    });
    TripState { cancelled: update.cancelled, observations, skipped, moved: moved.collect() }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
