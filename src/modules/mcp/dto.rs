//! Arguments of the tools. An unknown or misspelt one is refused by name, so that
//! a model can correct itself.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::model::ToolError;

/// The message only quotes the arguments of the caller, and briefly.
pub fn arguments<T: DeserializeOwned>(value: Value) -> Result<T, ToolError> {
    let value = if value.is_null() { Value::Object(Map::new()) } else { value };
    serde_json::from_value(value).map_err(|error| {
        let detail: String = error.to_string().chars().take(300).collect();
        ToolError(format!("invalid arguments: {detail}"))
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Nothing {}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindStop {
    pub query: String,
    #[serde(default)]
    pub carriers: Vec<String>,
    #[serde(default)]
    pub kinds: Vec<String>,
    pub limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindPlace {
    pub query: String,
    pub limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NextDepartures {
    pub stop_id: String,
    pub line_id: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanTrip {
    /// A stop id, or `lat,lon`.
    pub from: String,
    pub to: String,
    pub time: Option<String>,
    #[serde(default)]
    pub arrive_by: bool,
    pub max_walk_meters: Option<u32>,
    #[serde(default)]
    pub carriers: Vec<String>,
    #[serde(default)]
    pub kinds: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LiveVehicles {
    pub line_id: Option<String>,
    /// `lat,lon`.
    pub near: Option<String>,
    pub radius_meters: Option<f64>,
    pub limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LineInfo {
    pub line_id: Option<String>,
    pub query: Option<String>,
    #[serde(default)]
    pub carriers: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Alerts {
    pub line_id: Option<String>,
    pub stop_id: Option<String>,
    pub carrier: Option<String>,
    #[serde(default)]
    pub upcoming: bool,
    pub language: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Punctuality {
    pub period: Option<String>,
    pub line_id: Option<String>,
    pub carrier: Option<String>,
    pub kind: Option<String>,
    pub days: Option<String>,
    /// Ranks the lines instead: `late`, `punctual` or `cancelled` first.
    pub ranking: Option<String>,
    pub limit: Option<usize>,
}

/// `50.4669,4.8675`, inside the world.
pub fn point(text: &str) -> Option<(f64, f64)> {
    let (lat, lon) = text.split_once(',')?;
    let (lat, lon): (f64, f64) = (lat.trim().parse().ok()?, lon.trim().parse().ok()?);
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}
