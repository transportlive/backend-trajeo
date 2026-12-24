//! The last feeds of one carrier.

use super::model::{DROP_AFTER, FeedStatus, HIDE_AFTER, STALE_AFTER};
use crate::carriers::model::{FeedKind, Passage, Profile, RawTripUpdate, RawVehicle};

/// Trip updates and waiting times are read less often than positions.
const FRESH_UPDATES: i64 = 300;
const FRESH_ALERTS: i64 = 1_800;
/// Later than this, a measured position is said to be old at any pace.
const MOST_STALE_AFTER: i64 = 180;

pub struct Feeds {
    pub profile: &'static Profile,
    pub(super) vehicles: Vec<RawVehicle>,
    pub(super) positions_time: i64,
    pub(super) updates: Vec<RawTripUpdate>,
    pub(super) updates_time: i64,
    pub(super) passages: Vec<Passage>,
    pub(super) passages_time: i64,
    pub(super) alerts_time: i64,
    /// Age from which a vehicle is shown as stale. Longer than usual when the
    /// poller slows down.
    pub(super) stale_after: i64,
    /// Age from which a measured position leaves the map. Always later than the next
    /// reading, up to the age at which the apps hide it.
    pub(super) drop_after: i64,
}

impl Feeds {
    pub(super) fn new(profile: &'static Profile) -> Self {
        let measured = profile.capabilities.measured_positions;
        Self {
            profile,
            vehicles: Vec::new(),
            positions_time: 0,
            updates: Vec::new(),
            updates_time: 0,
            passages: Vec::new(),
            passages_time: 0,
            alerts_time: 0,
            stale_after: if measured { STALE_AFTER } else { FRESH_UPDATES },
            drop_after: DROP_AFTER,
        }
    }

    pub fn time(&self, kind: FeedKind) -> i64 {
        match kind {
            FeedKind::Positions => self.positions_time,
            FeedKind::TripUpdates => self.updates_time,
            FeedKind::WaitingTimes => self.passages_time,
            FeedKind::Alerts => self.alerts_time,
        }
    }

    /// The feed that puts vehicles on the map is read every `period` seconds:
    /// one missing answer must not turn them all stale.
    pub fn set_period(&mut self, period: i64) {
        let measured = self.profile.capabilities.measured_positions;
        let (usual, most) =
            if measured { (STALE_AFTER, MOST_STALE_AFTER) } else { (FRESH_UPDATES, HIDE_AFTER) };
        self.stale_after = (period.min(HIDE_AFTER) * 5 / 2).clamp(usual, most);
        self.drop_after = (period.min(HIDE_AFTER) + 60).clamp(DROP_AFTER, HIDE_AFTER);
    }

    /// A feed without a date was received again, unchanged: it still holds.
    pub fn confirm(&mut self, kind: FeedKind, now: i64) {
        match kind {
            FeedKind::Positions => {
                self.vehicles.iter_mut().for_each(|v| v.time = now);
                self.positions_time = now;
            }
            FeedKind::TripUpdates => self.updates_time = now,
            FeedKind::WaitingTimes => self.passages_time = now,
            FeedKind::Alerts => self.alerts_time = now,
        }
    }

    /// Time of the feed that puts its vehicles on the map.
    pub fn vehicles_time(&self) -> i64 {
        if self.profile.capabilities.measured_positions {
            self.positions_time
        } else {
            self.updates_time
        }
    }

    /// The moment at which what is known of its trips is judged: that of the
    /// last positions, or now when there are none.
    pub(super) fn reference(&self, now: i64) -> i64 {
        if self.profile.capabilities.measured_positions { self.positions_time } else { now }
    }

    pub(super) fn statuses(&self) -> impl Iterator<Item = FeedStatus> + '_ {
        let kinds =
            [FeedKind::Positions, FeedKind::TripUpdates, FeedKind::WaitingTimes, FeedKind::Alerts];
        kinds.into_iter().map(|kind| FeedStatus {
            carrier: self.profile.id,
            kind,
            time: self.time(kind),
            fresh_for: match kind {
                FeedKind::Positions => self.stale_after.max(180),
                FeedKind::TripUpdates | FeedKind::WaitingTimes => {
                    FRESH_UPDATES.max(self.stale_after)
                }
                FeedKind::Alerts => FRESH_ALERTS,
            },
        })
    }
}
