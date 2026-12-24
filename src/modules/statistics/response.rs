//! A zone as it was really counted. The figures themselves are in `model`.

use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Center {
    pub lat: f64,
    pub lon: f64,
}

/// What was really counted, for the map.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AreaView {
    pub center: Center,
    pub radius_meters: u32,
    pub from: i64,
    pub to: i64,
}
