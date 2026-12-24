//! A departure as the app receives it.

use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Departure {
    pub carrier_id: String,
    pub route_id: String,
    pub trip_id: String,
    pub headsign: String,
    pub stop_id: String,
    /// Where to wait, as written there.
    pub platform: Option<String>,
    pub scheduled: i64,
    pub expected: Option<i64>,
    /// Who says when it is expected: "operator", "computed" or "timetable".
    pub source: &'static str,
    pub cancelled: bool,
    pub live: bool,
    pub vehicle_handle: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DepartureList {
    pub feed_time: i64,
    pub items: Vec<Departure>,
}
