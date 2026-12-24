//! The zones and periods that statistics can be asked about.
//!
//! The answer to a question with exact limits, minus the answer to a slightly
//! different one, describes the few buses in between: one driver, on one day.
//! So the questions are rounded to a common grid. Two close questions are then
//! the same question, and two different ones are at least 250 m or one hour
//! apart. What is left of a difference disappears in the counts, which are
//! themselves published by steps of five; see `report::published`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::report::ZoneReport;
use crate::modules::history::circle::{Circle, MAX_RADIUS};

pub const HOUR: i64 = 3_600;
/// About 250 m at the latitude of Wallonia, in degrees x 1e5.
const LAT_STEP: i32 = 225;
const LON_STEP: i32 = 353;
/// The centre moves by 177 m at most: it always stays inside the smallest zone.
const RADIUS_STEP: u32 = 250;

/// A zone and a period on the grid: whole hours, `to` excluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Area {
    lat5: i32,
    lon5: i32,
    pub radius: u32,
    pub from: i64,
    pub to: i64,
}

fn floor(time: i64) -> i64 {
    time - time.rem_euclid(HOUR)
}

/// First whole hour that is not before.
pub fn ceil(time: i64) -> i64 {
    floor(time.saturating_add(HOUR - 1))
}

fn round(degrees: f64, step: i32) -> i32 {
    (degrees * 1e5 / f64::from(step)).round() as i32 * step
}

impl Area {
    /// The period ends with the last hour that is over at `end`, and has one
    /// hour at least.
    pub fn new((lat, lon): (f64, f64), radius: f64, (from, to): (i64, i64), end: i64) -> Self {
        let (from, to) = (from.clamp(0, end), to.clamp(0, end));
        let steps = (radius.min(MAX_RADIUS) / f64::from(RADIUS_STEP)).round() as u32;
        let to = ceil(to).min(floor(end));
        Self {
            lat5: round(lat, LAT_STEP),
            lon5: round(lon, LON_STEP),
            radius: steps.max(1) * RADIUS_STEP,
            from: floor(from).min(to - HOUR),
            to,
        }
    }

    pub fn circle(&self) -> Option<Circle> {
        let (lat, lon) = (f64::from(self.lat5) / 1e5, f64::from(self.lon5) / 1e5);
        Circle::new(lat, lon, self.radius.into())
    }

    pub fn view(&self) -> AreaView {
        AreaView {
            center: Center { lat: f64::from(self.lat5) / 1e5, lon: f64::from(self.lon5) / 1e5 },
            radius_meters: self.radius,
            from: self.from,
            to: self.to,
        }
    }
}

#[derive(Debug, Serialize)]
struct Center {
    lat: f64,
    lon: f64,
}

/// What was really counted, for the map.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AreaView {
    center: Center,
    radius_meters: u32,
    from: i64,
    to: i64,
}

type Key = (Area, Vec<String>);

/// The last answers. The hours of a question are over: its answer does not
/// change, and the same zone is not read again for the next widget or reader.
#[derive(Default)]
pub struct ZoneCache(Mutex<HashMap<Key, (Instant, Arc<ZoneReport>)>>);

/// Some 10 KB each at most.
const KEPT: usize = 128;
const KEPT_FOR: Duration = Duration::from_secs(600);

impl ZoneCache {
    fn lock(&self) -> MutexGuard<'_, HashMap<Key, (Instant, Arc<ZoneReport>)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `routes` must be sorted.
    pub fn get(&self, area: &Area, routes: &[String]) -> Option<Arc<ZoneReport>> {
        let found = self.lock().get(&(*area, routes.to_vec())).cloned();
        found.filter(|(at, _)| at.elapsed() < KEPT_FOR).map(|(_, report)| report)
    }

    pub fn put(&self, area: Area, routes: Vec<String>, report: Arc<ZoneReport>) {
        let mut kept = self.lock();
        kept.retain(|_, (at, _)| at.elapsed() < KEPT_FOR);
        if kept.len() >= KEPT
            && let Some(oldest) = kept.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone())
        {
            kept.remove(&oldest);
        }
        kept.insert((area, routes), (Instant::now(), report));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::geo::distance;

    #[test]
    fn questions_are_rounded_to_a_grid() {
        let now = 1_000 * HOUR + 700;
        for i in 0..2_000 {
            let (lat, lon) = (49.5 + f64::from(i) * 0.000_61, 3.0 + f64::from(i) * 0.001_57);
            let area = Area::new((lat, lon), 100.0, (0, HOUR), now);
            let view = area.view();
            let away = distance(lat, lon, view.center.lat, view.center.lon);
            assert!(away < 185.0, "{away}");
            assert!(area.circle().unwrap().contains(lat, lon));
        }
        let radius = |r| Area::new((50.0, 4.0), r, (0, HOUR), now).radius;
        assert_eq!([100.0, 374.0, 376.0, 5_000.0].map(radius), [250, 250, 500, 5_000]);
        let period = |from, to| {
            let area = Area::new((50.0, 4.0), 500.0, (from, to), now);
            (area.from / HOUR, area.to / HOUR)
        };
        assert_eq!(period(10, 20), (0, 1));
        assert_eq!(period(HOUR, 2 * HOUR), (1, 2));
        assert_eq!(period(HOUR - 1, 2 * HOUR + 1), (0, 3));
        // The hour in progress is not counted yet.
        assert_eq!(period(990 * HOUR, now), (990, 1_000));
        assert_eq!(period(now - 60, now), (999, 1_000));
    }

    #[test]
    fn the_cache_is_bounded() {
        let cache = ZoneCache::default();
        let area = |i: i64| Area::new((50.0, 4.0), 500.0, (i * HOUR, (i + 1) * HOUR), i64::MAX / 2);
        let empty = super::super::report::zone_report(&Default::default(), 0, 1);
        let empty = Arc::new(empty);
        for i in 0..300 {
            cache.put(area(i), Vec::new(), empty.clone());
        }
        assert_eq!(cache.lock().len(), KEPT);
        assert!(cache.get(&area(299), &[]).is_some() && cache.get(&area(0), &[]).is_none());
        assert!(cache.get(&area(299), &["R1".into()]).is_none());
    }
}
