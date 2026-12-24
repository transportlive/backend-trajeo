//! A question to the planner.

use serde::Deserialize;

use crate::modules::network::model::Selection;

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
