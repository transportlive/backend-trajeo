//! Builds the immutable live state served to clients, once per refresh.

use std::collections::HashMap;
use std::sync::Arc;

use bytes::Bytes;

use super::eta::{Known, Reading, delay_at, track};
use super::frame::*;
use super::handles::Handles;
use crate::bodies::Body;
use crate::crowding::Board;
use crate::feed::parse::{Alert, RawTripUpdate, RawVehicle};
use crate::gtfs::Timetable;
use crate::gtfs::days::DayCache;
use crate::gtfs::model::NONE;
use crate::time::{Day, local_day, service_origin};

/// Positions older than this are shown as stale, then dropped.
pub const STALE_AFTER: i64 = 60;
pub const DROP_AFTER: i64 = 300;

pub struct LiveVehicle {
    pub handle: u32,
    /// Trip index in the timetable, or `NONE`.
    pub trip: u32,
    pub day: Day,
    pub trip_id: String,
    /// Route index in the timetable, or `NONE`.
    pub route: u32,
    pub lat5: i32,
    pub lon5: i32,
    pub bearing: Option<u16>,
    pub speed_kmh: Option<u8>,
    pub time: i64,
    pub delay: Option<i32>,
    pub next: u32,
    pub at_stop: bool,
    pub stale: bool,
    pub crowding: u8,
    pub body: Body,
    /// Refresh in which the public record last changed.
    pub changed: u64,
}

impl LiveVehicle {
    pub fn lat(&self) -> f64 {
        f64::from(self.lat5) / 1e5
    }

    pub fn lon(&self) -> f64 {
        f64::from(self.lon5) / 1e5
    }

    fn record(&self) -> VehicleRecord {
        VehicleRecord {
            handle: self.handle,
            lat5: self.lat5,
            lon5: self.lon5,
            route: u16::try_from(self.route).unwrap_or(UNKNOWN_ROUTE),
            delay: self.delay,
            time: self.time as u32,
            bearing: self.bearing,
            speed_kmh: self.speed_kmh,
            crowding: self.crowding,
            flags: u8::from(self.at_stop) * FLAG_AT_STOP
                + u8::from(self.stale) * FLAG_STALE
                + (self.body.value << BODY_SHIFT),
        }
    }
}

#[derive(Clone, Default)]
pub struct TripState {
    pub cancelled: bool,
    pub known: Option<Known>,
    /// The observations before `known`, the last one first.
    earlier: Vec<Known>,
    /// Skipped stop positions, sorted.
    pub skipped: Vec<u32>,
}

impl TripState {
    /// First stop position not yet served at `now`. The feed sometimes predicts
    /// the next stops: those are still ahead.
    pub fn first_open(&self, now: i64) -> u32 {
        let mut observations = self.known.iter().chain(&self.earlier);
        observations.find(|k| k.time <= now).map_or(0, |k| k.position + 1)
    }
}

/// Observations kept for a trip. The feed predicts five stops at most.
const KEPT_OBSERVATIONS: usize = 8;

/// What is known about a trip at one of its stops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outlook {
    /// The bus already left this stop.
    Passed,
    /// No realtime basis: only the timetable is available.
    Unknown,
    Delay(i32),
}

pub struct LiveState {
    pub timetable: Arc<Timetable>,
    pub days: Arc<DayCache>,
    pub generation: u64,
    /// Time of the positions feed.
    pub feed_time: i64,
    pub alerts_time: i64,
    /// Sorted by handle.
    pub vehicles: Vec<LiveVehicle>,
    /// Encoded records, same order as `vehicles`.
    pub records: Vec<Record>,
    pub by_trip: HashMap<(u32, Day), u32>,
    pub trips: Arc<HashMap<(u32, Day), TripState>>,
    pub alerts: Arc<Vec<Alert>>,
    /// Handles gone since the previous generation.
    pub removed: Vec<u32>,
    /// Frames for clients that watch the whole network, encoded once.
    pub full_snapshot: Bytes,
    pub full_delta: Bytes,
}

impl LiveState {
    pub fn vehicle(&self, handle: u32) -> Option<&LiveVehicle> {
        self.vehicles.binary_search_by_key(&handle, |v| v.handle).ok().map(|i| &self.vehicles[i])
    }

    pub fn vehicle_of(&self, trip: u32, day: Day) -> Option<&LiveVehicle> {
        self.by_trip.get(&(trip, day)).map(|&i| &self.vehicles[i as usize])
    }

    pub fn trip_state(&self, trip: u32, day: Day) -> Option<&TripState> {
        self.trips.get(&(trip, day))
    }

    pub fn is_cancelled(&self, trip: u32, day: Day) -> bool {
        self.trip_state(trip, day).is_some_and(|s| s.cancelled)
    }

    pub fn is_skipped(&self, trip: u32, day: Day, position: u32) -> bool {
        self.trip_state(trip, day).is_some_and(|s| s.skipped.binary_search(&position).is_ok())
    }

    /// Delay expected at a stop, from the bus position if there is one, else
    /// from the last delay the operator measured.
    pub fn outlook(&self, trip: u32, day: Day, position: u32) -> Outlook {
        if let Some(vehicle) = self.vehicle_of(trip, day) {
            if vehicle.next > position {
                return Outlook::Passed;
            }
            return vehicle
                .delay
                .map_or(Outlook::Unknown, |d| Outlook::Delay(delay_at(position, d)));
        }
        let state = self.trip_state(trip, day);
        let Some((state, known)) = state.and_then(|s| Some((s, s.known?))) else {
            return Outlook::Unknown;
        };
        if state.first_open(self.feed_time) > position {
            return Outlook::Passed;
        }
        self.untracked_delay(trip, day, state, known)
            .map_or(Outlook::Unknown, |delay| Outlook::Delay(delay_at(position, delay)))
    }

    /// Delay of a trip without a bus on the map, if known recently enough.
    pub fn untracked_delay(
        &self,
        trip: u32,
        day: Day,
        state: &TripState,
        known: Known,
    ) -> Option<i32> {
        if self.feed_time - known.time > super::eta::KNOWN_DELAY_MAX_AGE {
            return None;
        }
        // Before the departure, the feed predicts absurd advances for some trips.
        let waiting =
            state.first_open(self.feed_time) == 0 && self.feed_time < self.departure(trip, day, 0);
        Some(if waiting { known.delay.max(0) } else { known.delay })
    }

    /// Scheduled departure and arrival as Unix times.
    pub fn departure(&self, trip: u32, day: Day, position: u32) -> i64 {
        service_origin(day) + i64::from(self.timetable.departure(trip, position))
    }

    pub fn arrival(&self, trip: u32, day: Day, position: u32) -> i64 {
        service_origin(day) + i64::from(self.timetable.arrival(trip, position))
    }
}

/// Keeps the last parsed feeds and turns them into a `LiveState`.
pub struct Engine {
    pub timetable: Arc<Timetable>,
    days: Arc<DayCache>,
    board: Arc<Board>,
    handles: Handles,
    vehicles: Vec<RawVehicle>,
    vehicles_time: i64,
    updates: Vec<RawTripUpdate>,
    trips: Arc<HashMap<(u32, Day), TripState>>,
    alerts: Arc<Vec<Alert>>,
    alerts_time: i64,
    last: Arc<LiveState>,
}

fn empty_state(timetable: Arc<Timetable>, days: Arc<DayCache>) -> Arc<LiveState> {
    let empty = |kind| encode_frame(kind, 0, [].iter(), &[]);
    Arc::new(LiveState {
        timetable,
        days,
        generation: 0,
        feed_time: 0,
        alerts_time: 0,
        vehicles: Vec::new(),
        records: Vec::new(),
        by_trip: HashMap::new(),
        trips: Arc::default(),
        alerts: Arc::default(),
        removed: Vec::new(),
        full_snapshot: empty(FrameKind::Snapshot),
        full_delta: empty(FrameKind::Delta),
    })
}

impl Engine {
    pub fn new(timetable: Arc<Timetable>, board: Arc<Board>) -> Self {
        let days = Arc::new(DayCache::default());
        Self {
            last: empty_state(timetable.clone(), days.clone()),
            timetable,
            days,
            board,
            handles: Handles::default(),
            vehicles: Vec::new(),
            vehicles_time: 0,
            updates: Vec::new(),
            trips: Arc::default(),
            alerts: Arc::default(),
            alerts_time: 0,
        }
    }

    pub fn state(&self) -> Arc<LiveState> {
        self.last.clone()
    }

    /// Replaces the timetable. The feeds are kept as ids, so they are resolved
    /// again against the new one.
    pub fn set_timetable(&mut self, timetable: Arc<Timetable>) {
        self.timetable = timetable;
        self.days = Arc::new(DayCache::default());
        self.resolve_updates();
    }

    pub fn set_vehicles(&mut self, time: i64, vehicles: Vec<RawVehicle>) {
        self.vehicles = vehicles;
        self.vehicles_time = time;
    }

    pub fn vehicles_time(&self) -> i64 {
        self.vehicles_time
    }

    pub fn set_alerts(&mut self, time: i64, alerts: Vec<Alert>) {
        self.alerts = Arc::new(alerts);
        self.alerts_time = time;
    }

    pub fn set_updates(&mut self, updates: Vec<RawTripUpdate>) {
        self.updates = updates;
        self.resolve_updates();
        // Only the last observations are needed again after a timetable change.
        for update in &mut self.updates {
            update.observations.sort_unstable_by_key(|o| std::cmp::Reverse(o.sequence));
            update.observations.truncate(KEPT_OBSERVATIONS);
            update.observations.shrink_to_fit();
        }
    }

    pub fn updates(&self) -> &[RawTripUpdate] {
        &self.updates
    }

    fn resolve_updates(&mut self) {
        let t = &self.timetable;
        let mut trips: HashMap<(u32, Day), TripState> = HashMap::with_capacity(self.updates.len());
        for update in &self.updates {
            let Some(trip) = t.find_trip(&update.trip_id) else { continue };
            let pattern = t.pattern_of(trip);
            let position = |sequence| t.position_of_sequence(pattern, sequence);
            let mut observations: Vec<Known> = update
                .observations
                .iter()
                .filter_map(|o| {
                    Some(Known { position: position(o.sequence)?, delay: o.delay, time: o.time })
                })
                .collect();
            observations.sort_unstable_by_key(|k| std::cmp::Reverse(k.position));
            observations.truncate(KEPT_OBSERVATIONS);
            let mut observations = observations.into_iter();
            let known = observations.next();
            let mut skipped: Vec<u32> =
                update.skipped.iter().filter_map(|&s| position(s)).collect();
            skipped.sort_unstable();
            let state = TripState {
                cancelled: update.cancelled,
                known,
                earlier: observations.collect(),
                skipped,
            };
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

    /// Computes and keeps the next state. `now` is the service clock.
    pub fn refresh(&mut self, now: i64) -> Arc<LiveState> {
        let generation = self.last.generation + 1;
        let t = self.timetable.clone();
        let mut vehicles = Vec::with_capacity(self.vehicles.len());
        for raw in &self.vehicles {
            let age = now - raw.time;
            if age > DROP_AFTER {
                continue;
            }
            let handle = self.handles.get(&raw.trip_id, raw.day);
            let previous = self.last.vehicle(handle);
            let trip = t.find_trip(&raw.trip_id);
            let tracked = trip.map(|trip| {
                let reading = Reading {
                    point: raw.point,
                    time: raw.time,
                    hint: raw.sequence.and_then(|s| t.position_of_sequence(t.pattern_of(trip), s)),
                    stopped: raw.stopped,
                    speed_kmh: raw.speed_kmh,
                };
                let known = self.trips.get(&(trip, raw.day)).and_then(|s| s.known);
                track(&t, trip, raw.day, &reading, known, previous.and_then(|p| p.delay))
            });
            // A stopped bus often reports no heading: keep the last one.
            let bearing = match raw.bearing {
                Some(0) if raw.speed_kmh.unwrap_or(0) == 0 => previous.and_then(|p| p.bearing),
                bearing => bearing,
            };
            let key = (raw.trip_id.clone(), raw.day);
            vehicles.push(LiveVehicle {
                handle,
                trip: trip.unwrap_or(NONE),
                day: raw.day,
                trip_id: raw.trip_id.clone(),
                route: trip
                    .map(|trip| t.pattern_of(trip).route)
                    .or_else(|| t.find_route(&raw.route_id))
                    .unwrap_or(NONE),
                lat5: raw.point.lat,
                lon5: raw.point.lon,
                bearing,
                speed_kmh: raw.speed_kmh,
                time: raw.time,
                delay: tracked.and_then(|t| t.delay),
                next: tracked.map_or(0, |t| t.next),
                at_stop: tracked.map_or(raw.stopped, |t| t.at_stop),
                stale: age > STALE_AFTER,
                crowding: self.board.summary(&key, now).level,
                body: self.board.body(&key, now),
                changed: generation,
            });
        }
        vehicles.sort_unstable_by_key(|v| v.handle);
        vehicles.dedup_by_key(|v| v.handle);

        let records: Vec<Record> = vehicles.iter().map(|v| v.record().encode()).collect();
        for (vehicle, record) in vehicles.iter_mut().zip(&records) {
            if let Ok(i) = self.last.vehicles.binary_search_by_key(&vehicle.handle, |v| v.handle)
                && self.last.records[i] == *record
            {
                vehicle.changed = self.last.vehicles[i].changed;
            }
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
        let feed_time = self.vehicles_time;
        let full_delta = encode_frame(FrameKind::Delta, feed_time, changed.into_iter(), &removed);
        let full_snapshot = encode_frame(FrameKind::Snapshot, feed_time, records.iter(), &[]);
        let by_trip = vehicles
            .iter()
            .enumerate()
            .filter(|(_, v)| v.trip != NONE)
            .map(|(i, v)| ((v.trip, v.day), i as u32))
            .collect();

        self.handles.forget_before(local_day(now) - 2);
        self.last = Arc::new(LiveState {
            timetable: t,
            days: self.days.clone(),
            generation,
            feed_time,
            alerts_time: self.alerts_time,
            vehicles,
            records,
            by_trip,
            trips: self.trips.clone(),
            alerts: self.alerts.clone(),
            removed,
            full_snapshot,
            full_delta,
        });
        self.last.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::Point5;
    use crate::testing::{DAY, line_timetable};

    fn raw(trip: &str, lon: f64, clock: i64) -> RawVehicle {
        RawVehicle {
            trip_id: trip.into(),
            route_id: "R1".into(),
            day: DAY,
            point: Point5::from_degrees(50.0, lon),
            bearing: Some(90),
            speed_kmh: Some(30),
            sequence: None,
            stopped: false,
            time: service_origin(DAY) + 8 * 3600 + clock,
        }
    }

    fn engine() -> Engine {
        Engine::new(Arc::new(line_timetable()), Arc::default())
    }

    fn at(clock: i64) -> i64 {
        service_origin(DAY) + 8 * 3600 + clock
    }

    #[test]
    fn deltas_carry_only_what_changed() {
        let mut engine = engine();
        engine.set_vehicles(at(60), vec![raw("1-A", 4.005, 60), raw("2-A", 4.005, 60)]);
        let first = engine.refresh(at(60));
        assert_eq!(first.full_snapshot[2], 2);
        assert_eq!(first.full_delta[2], 2);
        // One bus moves, the other is unchanged.
        engine.set_vehicles(at(75), vec![raw("1-A", 4.006, 75), raw("2-A", 4.005, 60)]);
        let second = engine.refresh(at(75));
        assert_eq!((second.full_delta[2], second.full_delta[4]), (1, 0));
        // Then the first leaves the feed.
        engine.set_vehicles(at(90), vec![raw("2-A", 4.005, 60)]);
        let third = engine.refresh(at(90));
        assert_eq!((third.full_delta[2], third.full_delta[4]), (0, 1));
        assert_eq!(third.vehicles.len(), 1);
    }

    #[test]
    fn stale_then_dropped() {
        let mut engine = engine();
        engine.set_vehicles(at(60), vec![raw("1-A", 4.005, 60)]);
        assert!(!engine.refresh(at(100)).vehicles[0].stale);
        assert!(engine.refresh(at(130)).vehicles[0].stale);
        assert!(engine.refresh(at(400)).vehicles.is_empty());
    }

    #[test]
    fn outlook_uses_position_then_known_delay() {
        let mut engine = engine();
        // At 08:05 half way between the 08:02 and 08:04 stops: 2 min late.
        engine.set_vehicles(at(300), vec![raw("1-A", 4.015, 300)]);
        engine.set_updates(vec![RawTripUpdate {
            trip_id: "2-A".into(),
            day: DAY,
            cancelled: false,
            observations: vec![crate::feed::parse::Observation {
                sequence: 1,
                delay: 90,
                time: at(290),
            }],
            skipped: vec![3],
        }]);
        let state = engine.refresh(at(300));
        let trip = state.timetable.find_trip("1-A").unwrap();
        assert_eq!(state.outlook(trip, DAY, 1), Outlook::Passed);
        let Outlook::Delay(delay) = state.outlook(trip, DAY, 3) else { panic!() };
        assert!((delay - 120).abs() <= 1);
        let other = state.timetable.find_trip("2-A").unwrap();
        assert_eq!(state.outlook(other, DAY, 0), Outlook::Passed);
        assert_eq!(state.outlook(other, DAY, 2), Outlook::Delay(90));
        assert!(state.is_skipped(other, DAY, 2));
        // No basis at all.
        assert_eq!(state.outlook(other, DAY + 1, 2), Outlook::Unknown);
    }

    #[test]
    fn repeated_trip_is_cancelled_only_if_all_entries_agree() {
        let mut engine = engine();
        let update = |cancelled| RawTripUpdate {
            trip_id: "1-A".into(),
            day: DAY,
            cancelled,
            observations: vec![],
            skipped: vec![],
        };
        let trip = engine.timetable.find_trip("1-A").unwrap();
        engine.set_updates(vec![update(true), update(true)]);
        assert!(engine.refresh(at(0)).is_cancelled(trip, DAY));
        engine.set_updates(vec![update(true), update(false)]);
        assert!(!engine.refresh(at(0)).is_cancelled(trip, DAY));
    }

    #[test]
    fn a_prediction_does_not_bring_back_the_stops_already_served() {
        let mut engine = engine();
        let seen = |sequence, clock| crate::feed::parse::Observation {
            sequence,
            delay: 60,
            time: at(clock),
        };
        // Seen at the first two stops, and predicted at the third one.
        engine.set_updates(vec![RawTripUpdate {
            trip_id: "1-A".into(),
            day: DAY,
            cancelled: false,
            observations: vec![seen(1, 60), seen(2, 180), seen(3, 300)],
            skipped: vec![],
        }]);
        engine.set_vehicles(at(200), vec![]);
        let state = engine.refresh(at(200));
        let trip = state.timetable.find_trip("1-A").unwrap();
        assert_eq!(state.outlook(trip, DAY, 0), Outlook::Passed);
        assert_eq!(state.outlook(trip, DAY, 1), Outlook::Passed);
        assert_eq!(state.outlook(trip, DAY, 2), Outlook::Delay(60));
        assert_eq!(state.outlook(trip, DAY, 3), Outlook::Delay(60));
    }

    #[test]
    fn a_trip_not_begun_is_never_predicted_early() {
        let mut engine = engine();
        engine.set_updates(vec![RawTripUpdate {
            trip_id: "1-A".into(),
            day: DAY,
            cancelled: false,
            observations: vec![crate::feed::parse::Observation {
                sequence: 3,
                delay: -1_740,
                time: at(-100),
            }],
            skipped: vec![],
        }]);
        engine.set_vehicles(at(-600), vec![]);
        let state = engine.refresh(at(-600));
        let trip = state.timetable.find_trip("1-A").unwrap();
        assert_eq!(state.outlook(trip, DAY, 1), Outlook::Delay(0));
    }
}
