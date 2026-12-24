//! Reports about a vehicle. The position is compared, then dropped.

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrowdingBody {
    pub vehicle_handle: u32,
    pub level: u8,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodyReport {
    pub vehicle_handle: u32,
    pub body: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}
