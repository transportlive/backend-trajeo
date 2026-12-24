//! Keeps the detours up to date: one computation for each refresh, and answers
//! that only read what was prepared.

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use arc_swap::ArcSwap;
use tracing::warn;

use super::announce;
use super::detector::Detector;
use super::model::{Fix, Shown};
use super::picture::draw;
use super::repository::{Files, pack_habits};
use crate::carriers::Registry;
use crate::carriers::model::Alert;
use crate::core::sync::lock;
use crate::core::time::local_day;
use crate::modules::vehicles::model::{Basis, LiveState};
use crate::timetable::model::NONE;

/// Alerts begin and end, even when nothing else changes.
const ALERTS_SECONDS: i64 = 120;
/// Habits change slowly, and their file is the larger one.
const HABITS_SECONDS: i64 = 6 * 3_600;

pub struct Detours {
    inner: Mutex<Inner>,
    shown: ArcSwap<Shown>,
    files: Files,
}

struct Inner {
    detector: Detector,
    /// As the operators sent them, to notice a change.
    received: Arc<Vec<Arc<Alert>>>,
    /// Those that announce a detour now.
    alerts: Vec<Arc<Alert>>,
    alerts_at: i64,
    habits_at: i64,
    is_drawn: bool,
}

impl Detours {
    /// `is_demo`: only then may made-up detours be read.
    pub fn open(dir: &Path, is_demo: bool) -> Result<Self> {
        let files = Files::open(dir)?;
        let (mut branches, habits) = files.load();
        branches.retain(|b| is_demo || !b.is_demo);
        let detector = Detector::restored(branches, habits);
        let inner = Inner {
            detector,
            received: Arc::default(),
            alerts: Vec::new(),
            alerts_at: 0,
            habits_at: 0,
            is_drawn: false,
        };
        Ok(Self { inner: Mutex::new(inner), shown: ArcSwap::default(), files })
    }

    pub fn shown(&self) -> Arc<Shown> {
        self.shown.load_full()
    }

    /// Takes in a new state of the network. Blocking: writes a small file when
    /// something changed.
    pub fn observe(&self, state: &LiveState, carriers: &Registry, now: i64) {
        let t = &state.timetable;
        let mut inner = lock(&self.inner);
        let inner = &mut *inner;
        let is_new = !Arc::ptr_eq(&inner.received, &state.alerts);
        let has_new_alerts = is_new || (now - inner.alerts_at).abs() >= ALERTS_SECONDS;
        if has_new_alerts {
            inner.received = state.alerts.clone();
            inner.alerts = announce::current(&state.alerts, now);
            inner.alerts_at = now;
        }
        // An estimated vehicle is always on its line: it proves nothing.
        let fixes = state
            .vehicles
            .iter()
            .filter(|v| v.basis == Basis::Measured && v.trip != NONE && !v.stale)
            .map(|v| Fix {
                trip: v.trip,
                day: v.day,
                point: crate::core::geo::Point5 { lat: v.lat5, lon: v.lon5 },
                time: v.time,
                bearing: v.bearing,
                speed_kmh: v.speed_kmh,
            });
        let alerts = &inner.alerts;
        let announced = |branch: &_| announce::is_announced(t, alerts, branch);
        let has_moved = inner.detector.observe(t, fixes, now, &announced);
        let before = self.shown.load();
        if !has_moved && !has_new_alerts && inner.is_drawn && before.timetable == t.version {
            return;
        }
        // A detour can be observed where positions come with their trip: an
        // operator without delays does not say which trip a vehicle makes.
        let is_observed = |id: &str| {
            let known = carriers.get(id).map(|c| c.profile().capabilities);
            known.is_some_and(|c| c.measured_positions && c.delays)
        };
        let announcements = announce::announcements(t, alerts, is_observed);
        let shown = draw(t, &inner.detector.branches, alerts, announcements);
        inner.is_drawn = true;
        if shown.tag != before.tag {
            self.shown.store(Arc::new(shown));
        }
        if has_moved {
            self.save_current(inner);
        }
    }

    fn save_current(&self, inner: &Inner) {
        let branches = inner.detector.branches.iter().filter(|b| b.is_shown());
        if let Err(error) = self.files.save_current(branches) {
            warn!(%error, "detours in progress not saved");
        }
    }

    /// Before the server stops, and from time to time.
    pub fn flush(&self, now: i64, is_last: bool) -> Result<()> {
        let habits = {
            let mut inner = lock(&self.inner);
            if !is_last && (now - inner.habits_at).abs() < HABITS_SECONDS {
                return Ok(());
            }
            inner.habits_at = now;
            inner.detector.habits.purge(local_day(now));
            if !inner.detector.habits.take_changed() {
                return Ok(());
            }
            pack_habits(&inner.detector.habits)
        };
        // Without the lock: a slow disk must not hold back the vehicles.
        self.files.save_habits(&habits).inspect_err(|_| {
            lock(&self.inner).detector.habits.set_changed();
        })?;
        Ok(())
    }
}
