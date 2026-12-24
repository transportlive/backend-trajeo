//! Live figures, and a dataset as described to the public.

use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dataset {
    pub id: String,
    /// Stable name of this kind of dataset, for apps with their own texts.
    pub kind: &'static str,
    pub title: String,
    pub period: String,
    pub format: &'static str,
    pub bytes: u64,
    pub updated_at: i64,
    pub url: String,
    pub license: &'static str,
    pub attribution: String,
    pub method: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStats {
    pub feed_time: i64,
    pub vehicles: usize,
    /// Vehicles with a known delay.
    pub measured: usize,
    pub on_time: usize,
    pub late: usize,
    pub early: usize,
    pub on_time_definition_seconds: i32,
    pub cancelled_trips: usize,
    pub active_routes: usize,
}
