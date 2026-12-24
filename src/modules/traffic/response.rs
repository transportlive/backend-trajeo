//! What the app receives.

use serde::Serialize;

use super::model::Verdict;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficView {
    /// When the states were computed; null = not yet.
    pub time: Option<i64>,
    /// The positions are those of a recording.
    pub demo: bool,
    /// The states come from the passages of this many minutes.
    pub window_minutes: i64,
    pub area: AreaView,
    pub items: Vec<SectionView>,
}

/// What is known around here. Metres, one direction at a time.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AreaView {
    /// Streets with a bus.
    pub served_meters: u64,
    pub free_meters: u64,
    pub slow_meters: u64,
    pub jammed_meters: u64,
}

#[derive(Serialize)]
pub struct SectionView {
    pub id: u32,
    pub state: &'static str,
    /// Encoded polyline, in the direction of the buses.
    pub line: String,
    /// Times slower than normal, to the nearest half; at most 4.
    pub ratio: f64,
    pub trips: u8,
    pub minutes: u8,
    pub reference: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

impl SectionView {
    pub fn new(verdict: &Verdict, line: String, ends: [Option<String>; 2]) -> Self {
        let [from, to] = ends;
        Self {
            id: verdict.section,
            state: verdict.state.name(),
            line,
            ratio: f64::from(verdict.halves) / 2.0,
            trips: verdict.trips,
            minutes: verdict.minutes,
            reference: verdict.reference.name(),
            from,
            to,
        }
    }
}
