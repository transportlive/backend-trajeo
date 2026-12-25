//! Routes and stops as the app receives them.

use std::collections::BTreeMap;

use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteView {
    pub index: u32,
    pub id: String,
    pub carrier_id: String,
    pub short_name: String,
    pub long_name: String,
    pub color: String,
    pub text_color: String,
    #[serde(rename = "type")]
    pub route_type: u32,
    pub kind: &'static str,
    /// Tells apart lines of one carrier with the same number.
    pub area: Option<&'static str>,
}

/// The name used everywhere else in the API, then the one of this language.
#[derive(Serialize)]
pub struct NameList<'a> {
    pub language: &'static str,
    pub names: BTreeMap<&'a str, &'a str>,
}

/// Thousands of lines: written directly, without a `Value` in between.
#[derive(Serialize)]
pub struct RouteList<'a> {
    pub version: &'a str,
    pub items: Vec<RouteView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StopView {
    pub id: String,
    pub carrier_id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub kind: &'static str,
    /// Vehicles that serve it.
    pub kinds: Vec<&'static str>,
    pub parent_id: Option<String>,
    pub wheelchair: u8,
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectionView {
    pub direction_id: u32,
    pub headsign: String,
    /// Encoded polyline, when the operator publishes one.
    pub shape: Option<String>,
    pub stops: Vec<StopView>,
}

/// `A` = an alert, described by its own module.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteDetail<A> {
    pub feed_time: i64,
    pub route: RouteView,
    pub directions: Vec<DirectionView>,
    pub alerts: Vec<A>,
    pub live_vehicles: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteShapes {
    pub route_id: String,
    /// Encoded polylines, the most used first. Empty when the operator publishes none.
    pub shapes: Vec<String>,
}

#[derive(Serialize)]
pub struct ShapeList {
    pub items: Vec<RouteShapes>,
}

#[derive(Serialize)]
pub struct StopList {
    pub items: Vec<StopView>,
    pub truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StopDetail<A> {
    pub feed_time: i64,
    pub stop: StopView,
    pub platforms: Vec<StopView>,
    pub routes: Vec<RouteView>,
    pub alerts: Vec<A>,
}

#[derive(Serialize)]
pub struct SearchResult {
    pub routes: Vec<RouteView>,
    pub stops: Vec<StopView>,
}
