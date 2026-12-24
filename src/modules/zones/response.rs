//! A saved zone, and the figures of a circle.

use serde::Serialize;

use super::model::Zone;
use crate::core::http::extract::Position;
use crate::modules::statistics::model::{Coverage, DayCount, HourCount, RouteDelay, ZoneReport};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneView {
    pub id: String,
    pub name: String,
    pub center: Position,
    pub radius_meters: u32,
}

impl From<&Zone> for ZoneView {
    fn from(zone: &Zone) -> Self {
        Self {
            id: zone.id.clone(),
            name: zone.name.clone(),
            center: Position { lat: zone.lat, lon: zone.lon },
            radius_meters: zone.radius,
        }
    }
}

/// `A` = the circle that was really counted.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneFigures<'a, A> {
    demo: bool,
    /// Those whose positions are recorded.
    carriers: &'a [&'static str],
    zone: A,
    coverage: Coverage,
    passages: Option<u64>,
    median_delay: Option<i32>,
    vehicles_per_hour: &'a [HourCount],
    routes: &'a [RouteDelay],
    days: &'a [DayCount],
}

pub fn statistics<'a, A>(
    zone: A,
    report: &'a ZoneReport,
    demo: bool,
    carriers: &'a [&'static str],
) -> ZoneFigures<'a, A> {
    ZoneFigures {
        demo,
        carriers,
        zone,
        coverage: report.coverage,
        passages: report.passages,
        median_delay: report.median_delay,
        vehicles_per_hour: &report.hours,
        routes: &report.routes,
        days: &report.days,
    }
}
