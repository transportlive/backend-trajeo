//! An alert in one language.

use serde::Serialize;

use crate::carriers::model::Alert;

#[derive(Serialize)]
pub struct Period {
    pub start: Option<i64>,
    pub end: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertView {
    pub id: String,
    pub carrier_id: &'static str,
    pub header: String,
    pub description: String,
    pub url: Option<String>,
    pub cause: u32,
    pub effect: u32,
    pub active: bool,
    pub periods: Vec<Period>,
    pub route_ids: Vec<String>,
    pub stop_ids: Vec<String>,
    pub trip_ids: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertList {
    pub feed_time: i64,
    pub items: Vec<AlertView>,
    pub next_cursor: Option<String>,
}

pub fn alert_view(alert: &Alert, language: &str, now: i64) -> AlertView {
    // The app opens this link: nothing but https goes through.
    let url = Some(alert.url.get(language)).filter(|u| u.starts_with("https://"));
    AlertView {
        id: alert.id.clone(),
        carrier_id: alert.carrier,
        header: alert.header.get(language).to_owned(),
        description: alert.description.get(language).to_owned(),
        url: url.map(str::to_owned),
        cause: alert.cause,
        effect: alert.effect,
        active: alert.is_active(now),
        periods: alert.periods.iter().map(|&(start, end)| Period { start, end }).collect(),
        route_ids: alert.routes.clone(),
        stop_ids: alert.stops.clone(),
        trip_ids: alert.trips.clone(),
    }
}
