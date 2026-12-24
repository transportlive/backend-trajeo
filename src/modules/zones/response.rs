//! A saved zone, and the figures of a circle.

use serde_json::{Value, json};

use super::model::Zone;
use crate::modules::statistics::area::Area;
use crate::modules::statistics::response::ZoneReport;

pub fn zone_view(zone: &Zone) -> Value {
    json!({
        "id": zone.id,
        "name": zone.name,
        "center": {"lat": zone.lat, "lon": zone.lon},
        "radiusMeters": zone.radius,
    })
}

/// `carriers`: those whose positions are recorded.
pub fn statistics(
    area: &Area,
    report: &ZoneReport,
    demo: bool,
    carriers: &[&'static str],
) -> Value {
    json!({
        "demo": demo,
        "carriers": carriers,
        "zone": area.view(),
        "coverage": report.coverage,
        "passages": report.passages,
        "medianDelay": report.median_delay,
        "vehiclesPerHour": report.hours,
        "routes": report.routes,
        "days": report.days,
    })
}
