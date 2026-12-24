//! JSON shapes shared by several endpoints.

use serde::Serialize;

use crate::feed::parse::Alert;
use crate::gtfs::Timetable;
use crate::gtfs::model::NONE;
use crate::live::engine::{LiveState, LiveVehicle};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteView {
    pub index: u32,
    pub id: String,
    pub short_name: String,
    pub long_name: String,
    pub color: String,
    pub text_color: String,
    #[serde(rename = "type")]
    pub route_type: u32,
    pub kind: &'static str,
}

/// Kind of vehicle, from the GTFS route type.
pub fn vehicle_kind(route_type: u32) -> &'static str {
    match route_type {
        0 => "tram",
        1 => "metro",
        _ => "bus",
    }
}

pub fn route(t: &Timetable, index: u32) -> RouteView {
    let route = &t.routes[index as usize];
    RouteView {
        index,
        id: t.text(route.id).to_owned(),
        short_name: t.text(route.short_name).to_owned(),
        long_name: t.text(route.long_name).to_owned(),
        color: format!("{:06X}", route.color),
        text_color: format!("{:06X}", route.text_color),
        route_type: route.kind,
        kind: vehicle_kind(route.kind),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StopView {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub kind: &'static str,
    pub parent_id: Option<String>,
    pub wheelchair: u16,
    pub platform: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
}

pub fn stop(t: &Timetable, index: u32) -> StopView {
    let stop = &t.stops[index as usize];
    StopView {
        id: t.text(stop.id).to_owned(),
        name: t.text(stop.name).to_owned(),
        lat: stop.lat(),
        lon: stop.lon(),
        kind: if stop.is_station == 1 { "station" } else { "stop" },
        parent_id: (stop.parent != NONE)
            .then(|| t.text(t.stops[stop.parent as usize].id).to_owned()),
        wheelchair: stop.wheelchair,
        platform: Some(t.text(stop.platform)).filter(|p| !p.is_empty()).map(str::to_owned),
        sequence: None,
    }
}

#[derive(Serialize)]
pub struct Period {
    pub start: Option<i64>,
    pub end: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertView {
    pub id: String,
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

pub fn alert(alert: &Alert, language: &str, now: i64) -> AlertView {
    // The app opens this link: nothing but https goes through.
    let url = Some(alert.url.get(language)).filter(|u| u.starts_with("https://"));
    AlertView {
        id: alert.id.clone(),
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VehicleView {
    pub handle: u32,
    pub route_id: Option<String>,
    pub trip_id: String,
    pub headsign: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub bearing: Option<u16>,
    pub speed_kmh: Option<u8>,
    pub delay: Option<i32>,
    pub crowding: u8,
    pub at_stop: bool,
    pub stale: bool,
    pub position_time: i64,
}

pub fn vehicle(state: &LiveState, v: &LiveVehicle) -> VehicleView {
    let t = &state.timetable;
    VehicleView {
        handle: v.handle,
        route_id: route_id(t, v.route),
        trip_id: v.trip_id.clone(),
        headsign: (v.trip != NONE).then(|| t.text(t.trips[v.trip as usize].headsign).to_owned()),
        lat: v.lat(),
        lon: v.lon(),
        bearing: v.bearing,
        speed_kmh: v.speed_kmh,
        delay: v.delay,
        crowding: v.crowding,
        at_stop: v.at_stop,
        stale: v.stale,
        position_time: v.time,
    }
}

pub fn route_id(t: &Timetable, route: u32) -> Option<String> {
    (route != NONE).then(|| t.text(t.routes[route as usize].id).to_owned())
}
