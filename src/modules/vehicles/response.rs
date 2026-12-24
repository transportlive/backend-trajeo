//! A vehicle and its next stops as the app receives them.

use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleView<C> {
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
    pub crowding: C,
    pub at_stop: bool,
    pub stale: bool,
    pub position_time: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleList {
    pub feed_time: i64,
    pub items: Vec<VehicleView<u8>>,
}

/// `C` and `B` = what riders say of the crowding and of the body.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleDetail<C, B> {
    #[serde(flatten)]
    pub vehicle: VehicleView<C>,
    pub body: B,
    pub feed_time: i64,
    pub start_date: String,
    pub next_stops: Vec<NextStop>,
    pub direction_id: Option<u32>,
    pub shape: Option<String>,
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
