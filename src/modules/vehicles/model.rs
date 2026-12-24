//! The live state: every vehicle on the road and what is known of the trips.

use std::collections::HashMap;
use std::sync::Arc;

use bytes::Bytes;

use super::eta::{Known, delay_at};
use super::frame::*;
use crate::carriers::model::{Alert, FeedKind};
use crate::carriers::selection::Selection;
use crate::core::time::{Day, service_origin};
use crate::modules::reports::bodies::Body;
use crate::timetable::Timetable;
use crate::timetable::days::DayCache;
use crate::timetable::model::NONE;

/// Positions older than this are shown as stale, then dropped.
pub const STALE_AFTER: i64 = 60;

pub const DROP_AFTER: i64 = 300;
/// The apps hide any position from this age.
pub const HIDE_AFTER: i64 = 600;

/// How the position of a vehicle, and its trip, are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    /// Position and trip come from the operator.
    Measured,
    /// The position is measured, the trip is our guess.
    Unlinked,
    /// The operator reports the trip as running; the position is computed.
    Estimated,
}

pub struct LiveVehicle {
    pub handle: u32,
    pub carrier: &'static str,
    /// Trip index in the timetable, or `NONE`.
    pub trip: u32,
    pub basis: Basis,
    pub day: Day,
    /// Id of the trip, or our own key for a vehicle without one.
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

    pub fn is_estimated(&self) -> bool {
        self.basis == Basis::Estimated
    }

    /// Id of the trip, when the operator gives it.
    pub fn published_trip(&self) -> Option<&str> {
        (self.basis != Basis::Unlinked).then_some(self.trip_id.as_str())
    }

    pub fn is_in(&self, t: &Timetable, selection: &Selection) -> bool {
        if self.route == NONE {
            return selection.has_carrier(self.carrier) && selection.has_any_kind();
        }
        selection.has_route(t, self.route)
    }

    pub(super) fn record(&self) -> VehicleRecord {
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
                + u8::from(self.is_estimated()) * FLAG_ESTIMATED
                + (self.body.value << BODY_SHIFT),
        }
    }
}

#[derive(Clone, Default)]
pub struct TripState {
    pub cancelled: bool,
    /// Delays announced at the stops, by position. Some feeds also predict the
    /// next stops.
    pub observations: Vec<Known>,
    /// Skipped stop positions, sorted.
    pub skipped: Vec<u32>,
    /// Stops served at another platform than planned.
    pub moved: Vec<(u32, u32)>,
}

impl TripState {
    /// The farthest one along the trip.
    pub fn known(&self) -> Option<Known> {
        self.observations.last().copied()
    }

    /// First stop position not yet served at `now`: predictions are still ahead.
    pub fn first_open(&self, now: i64) -> u32 {
        let mut observations = self.observations.iter().rev();
        observations.find(|k| k.time <= now).map_or(0, |k| k.position + 1)
    }

    /// The one announced for this stop, else the last one before it, else the
    /// first one after it.
    pub fn nearest(&self, position: u32) -> Option<Known> {
        let after = self.observations.partition_point(|k| k.position <= position);
        self.observations.get(after.saturating_sub(1)).copied()
    }

    pub fn delay_at(&self, position: u32) -> Option<i32> {
        self.nearest(position).map(|k| k.delay)
    }

    /// Stop served at a position, when it is not the planned one.
    pub fn moved_to(&self, position: u32) -> Option<u32> {
        self.moved.iter().find(|(p, _)| *p == position).map(|(_, stop)| *stop)
    }
}

/// What is known about a trip at one of its stops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outlook {
    /// The bus already left this stop.
    Passed,
    /// No realtime basis: only the timetable is available.
    Unknown,
    Delay(i32),
}

/// Vehicles announced at a stop for a route: time, and whether it is measured.
pub type Passages = HashMap<(u32, u32), Vec<(i64, bool)>>;

#[derive(Clone, Copy, Debug)]
pub struct FeedStatus {
    pub carrier: &'static str,
    pub kind: FeedKind,
    /// Zero = never received.
    pub time: i64,
    /// Seconds after which it is old.
    pub fresh_for: i64,
}

impl FeedStatus {
    pub fn is_fresh(&self, now: i64) -> bool {
        self.time > 0 && now - self.time <= self.fresh_for
    }
}

pub struct LiveState {
    pub timetable: Arc<Timetable>,
    pub days: Arc<DayCache>,
    pub generation: u64,
    /// When it was made, by the clock of the service.
    pub time: i64,
    /// The most recent feed that puts vehicles on the map, all carriers together.
    pub feed_time: i64,
    /// The most recent feed of measured positions.
    pub measured_time: i64,
    pub alerts_time: i64,
    pub feeds: Vec<FeedStatus>,
    /// For each part of the timetable, the moment its positions describe.
    pub references: Vec<i64>,
    /// Sorted by handle.
    pub vehicles: Vec<LiveVehicle>,
    /// Encoded records, same order as `vehicles`.
    pub records: Vec<Record>,
    pub by_trip: HashMap<(u32, Day), u32>,
    pub trips: Arc<HashMap<(u32, Day), TripState>>,
    pub alerts: Arc<Vec<Arc<Alert>>>,
    pub passages: Arc<Passages>,
    /// Handles gone since the previous generation.
    pub removed: Vec<u32>,
    /// Frames for clients that watch the whole network, encoded once.
    pub full_snapshot: Vec<Bytes>,
    pub full_delta: Vec<Bytes>,
}

impl LiveState {
    pub fn vehicle(&self, handle: u32) -> Option<&LiveVehicle> {
        self.vehicles.binary_search_by_key(&handle, |v| v.handle).ok().map(|i| &self.vehicles[i])
    }

    /// The vehicle seen on this trip.
    pub fn vehicle_of(&self, trip: u32, day: Day) -> Option<&LiveVehicle> {
        self.shown_for(trip, day).filter(|v| !v.is_estimated())
    }

    /// The vehicle on the map for this trip, at a measured place or not.
    pub fn shown_for(&self, trip: u32, day: Day) -> Option<&LiveVehicle> {
        self.by_trip.get(&(trip, day)).map(|&i| &self.vehicles[i as usize])
    }

    /// The moment at which what is known of a trip is judged.
    pub fn reference(&self, trip: u32) -> i64 {
        self.references[self.timetable.route_of(trip).part as usize]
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
        let Some(state) = self.trip_state(trip, day) else { return Outlook::Unknown };
        if state.first_open(self.reference(trip)) > position {
            return Outlook::Passed;
        }
        self.untracked_delay(trip, day, state, position)
            .map_or(Outlook::Unknown, |delay| Outlook::Delay(delay_at(position, delay)))
    }

    /// Delay at a stop of a trip without a bus on the map, if the operator gave
    /// one recently enough.
    pub fn untracked_delay(
        &self,
        trip: u32,
        day: Day,
        state: &TripState,
        position: u32,
    ) -> Option<i32> {
        let delay = state.delay_at(position).filter(|_| self.is_recent(trip, state))?;
        Some(if self.is_waiting(trip, day, state) { delay.max(0) } else { delay })
    }

    /// Did the operator speak of this trip recently enough?
    pub fn is_recent(&self, trip: u32, state: &TripState) -> bool {
        let age = |known: Known| self.reference(trip) - known.time;
        state.known().is_some_and(|k| age(k) <= super::eta::KNOWN_DELAY_MAX_AGE)
    }

    /// Before the departure, the feed predicts absurd advances for some trips.
    pub fn is_waiting(&self, trip: u32, day: Day, state: &TripState) -> bool {
        let reference = self.reference(trip);
        state.first_open(reference) == 0 && reference < self.departure(trip, day, 0)
    }

    /// Platform that a trip really uses at a stop position.
    pub fn stop_served(&self, trip: u32, day: Day, position: u32) -> u32 {
        let moved = self.trip_state(trip, day).and_then(|s| s.moved_to(position));
        moved.unwrap_or_else(|| {
            let t = &self.timetable;
            t.stop_at(t.pattern_of(trip), position)
        })
    }

    /// Scheduled departure and arrival as Unix times.
    pub fn departure(&self, trip: u32, day: Day, position: u32) -> i64 {
        service_origin(day) + i64::from(self.timetable.departure(trip, position))
    }

    pub fn arrival(&self, trip: u32, day: Day, position: u32) -> i64 {
        service_origin(day) + i64::from(self.timetable.arrival(trip, position))
    }
}
