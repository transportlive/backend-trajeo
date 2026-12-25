//! A detour as the app reads it.

use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineView {
    pub route_id: String,
    pub direction: u32,
    pub headsign: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WayView {
    pub state: &'static str,
    /// Encoded polylines, in the order of travel.
    pub path: String,
    pub skipped: String,
    pub lines: Vec<LineView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StopView {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub route_ids: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeView {
    pub alert_id: String,
    pub carrier_id: &'static str,
    pub header: String,
    pub description: String,
    pub language: Option<String>,
    pub url: Option<String>,
    /// The operator names a stop of this very place.
    pub same_place: bool,
}

/// What a trip of the question leaves out.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PassageView {
    pub trip_id: String,
    /// Last stop before, first stop after: a journey between them is concerned.
    pub after_stop_id: Option<String>,
    pub before_stop_id: Option<String>,
    pub missed_stop_ids: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetourView {
    pub id: String,
    /// Made by a development tool: nothing of it is real.
    pub demo: bool,
    pub state: &'static str,
    pub confidence: &'static str,
    pub since: i64,
    pub last_seen: i64,
    pub ended: Option<i64>,
    pub vehicles: u32,
    pub bounds: [f64; 4],
    pub ways: Vec<WayView>,
    pub stops: Vec<StopView>,
    pub notices: Vec<NoticeView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub passages: Vec<PassageView>,
}

/// Announced by an operator whose vehicles are not observed.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnouncementView {
    pub notice: NoticeView,
    pub since: Option<i64>,
    pub route_ids: Vec<String>,
    pub stops: Vec<StopView>,
}

#[derive(Default, Serialize)]
pub struct DetourList {
    pub detours: Vec<DetourView>,
    pub announced: Vec<AnnouncementView>,
}
