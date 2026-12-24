//! A vehicle and its next stops as the app receives them.

use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleView {
    pub handle: u32,
    pub carrier_id: &'static str,
    pub kind: &'static str,
    /// The position is computed: the operator gives none.
    pub estimated: bool,
    pub route_id: Option<String>,
    /// Absent when the operator does not name the trip.
    pub trip_id: Option<String>,
    pub headsign: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub bearing: Option<u16>,
    pub speed_kmh: Option<u8>,
    pub delay: Option<i32>,
    pub crowding: u8,
    pub at_stop: bool,
    pub stale: bool,
    pub position_time: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NextStop {
    pub stop_id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub sequence: u32,
    pub scheduled: i64,
    pub expected: Option<i64>,
    pub skipped: bool,
}
