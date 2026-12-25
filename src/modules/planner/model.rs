//! A question to the planner, and a journey that can be kept.

use serde::{Deserialize, Serialize};

use crate::carriers::selection::Selection;
use crate::core::time::Day;

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Position {
    pub lat: f64,
    pub lon: f64,
}

impl Position {
    pub fn is_valid(&self) -> bool {
        (-90.0..=90.0).contains(&self.lat) && (-180.0..=180.0).contains(&self.lon)
    }
}

pub struct Request {
    pub from: Position,
    pub to: Position,
    pub time: i64,
    pub arrive_by: bool,
    pub max_walk_meters: u32,
    pub selection: Selection,
}

/// One journey, small enough to be stored: no shape and no stop on the way.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Way {
    pub departure: i64,
    pub arrival: i64,
    pub walk_meters: u32,
    /// Never empty.
    pub rides: Vec<WayRide>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct WayRide {
    /// "bus", "tram", "metro" or "train".
    pub kind: String,
    pub carrier: String,
    pub route_id: String,
    pub line: String,
    pub headsign: String,
    pub trip_id: String,
    /// Service day of the trip.
    pub day: Day,
    /// Positions of the two stops in the trip.
    pub board: u32,
    pub alight: u32,
    pub departure: i64,
    pub arrival: i64,
    pub from: WayStop,
    pub to: WayStop,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct WayStop {
    pub id: String,
    pub name: String,
    pub platform: Option<String>,
}
