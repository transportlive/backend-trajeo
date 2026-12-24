//! Itineraries as the app receives them.

use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub name: Option<String>,
    pub stop_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    pub stop_id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub scheduled: i64,
    pub expected: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Leg {
    /// "walk", or the kind of the vehicle.
    pub mode: &'static str,
    pub carrier_id: Option<String>,
    pub from: Place,
    pub to: Place,
    pub departure: i64,
    pub arrival: i64,
    pub scheduled_departure: Option<i64>,
    pub scheduled_arrival: Option<i64>,
    pub route_id: Option<String>,
    pub trip_id: Option<String>,
    pub headsign: Option<String>,
    pub vehicle_handle: Option<u32>,
    pub walk_meters: Option<u32>,
    pub stops: Vec<Call>,
    /// Null when the operator publishes none.
    pub shape: Option<String>,
    pub delay: Option<i32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Itinerary {
    pub departure: i64,
    pub arrival: i64,
    pub transfers: u32,
    pub walk_meters: u32,
    /// In travel order: one ticket for each.
    pub carriers: Vec<String>,
    pub legs: Vec<Leg>,
}

pub fn plan(feed_time: i64, arrive_by: bool, itineraries: &[Itinerary]) -> Value {
    json!({
        "feedTime": feed_time,
        "walkingApproximate": true,
        "ranking": if arrive_by { "latestDeparture" } else { "earliestArrival" },
        "itineraries": itineraries,
    })
}
