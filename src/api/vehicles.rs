use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::error::{ApiError, ApiResult};
use super::extract::{Query, parse_bbox, parse_ids};
use super::views;
use crate::app::App;
use crate::geo::encode_polyline;
use crate::gtfs::Timetable;
use crate::gtfs::model::NONE;
use crate::live::engine::{LiveState, LiveVehicle, Outlook};
use crate::time::format_day;

#[derive(Deserialize)]
pub struct Filter {
    bbox: Option<String>,
    routes: Option<String>,
}

/// Route indexes of the ids. Unknown ids simply match nothing.
pub fn route_set(t: &Timetable, ids: &[String]) -> Option<HashSet<u32>> {
    (!ids.is_empty()).then(|| ids.iter().filter_map(|id| t.find_route(id)).collect())
}

pub async fn list(
    State(app): State<Arc<App>>,
    Query(filter): Query<Filter>,
) -> ApiResult<Json<Value>> {
    let bbox = parse_bbox(filter.bbox.as_deref())?;
    let state = app.state();
    let routes = route_set(&state.timetable, &parse_ids(filter.routes.as_deref())?);
    let items: Vec<_> = state
        .vehicles
        .iter()
        .filter(|v| bbox.is_none_or(|b| b.contains(v.lat(), v.lon())))
        .filter(|v| routes.as_ref().is_none_or(|r| r.contains(&v.route)))
        .map(|v| views::vehicle(&state, v))
        .collect();
    Ok(Json(json!({"feedTime": state.feed_time, "items": items})))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NextStop {
    stop_id: String,
    name: String,
    lat: f64,
    lon: f64,
    sequence: u32,
    scheduled: i64,
    expected: Option<i64>,
    skipped: bool,
}

fn next_stops(state: &LiveState, vehicle: &LiveVehicle) -> Vec<NextStop> {
    if vehicle.trip == NONE {
        return Vec::new();
    }
    let t = &state.timetable;
    let pattern = t.pattern_of(vehicle.trip);
    (vehicle.next..pattern.stop_count)
        .map(|position| {
            let stop = &t.stops[t.stop_at(pattern, position) as usize];
            // The last stop has no departure that matters.
            let scheduled = if position + 1 == pattern.stop_count {
                state.arrival(vehicle.trip, vehicle.day, position)
            } else {
                state.departure(vehicle.trip, vehicle.day, position)
            };
            let expected = match state.outlook(vehicle.trip, vehicle.day, position) {
                // The bus has not passed: it cannot be expected in the past.
                Outlook::Delay(delay) => Some((scheduled + i64::from(delay)).max(vehicle.time)),
                _ => None,
            };
            NextStop {
                stop_id: t.text(stop.id).to_owned(),
                name: t.text(stop.name).to_owned(),
                lat: stop.lat(),
                lon: stop.lon(),
                sequence: u32::from(t.pattern_sequences[(pattern.first_stop + position) as usize]),
                scheduled,
                expected,
                skipped: state.is_skipped(vehicle.trip, vehicle.day, position),
            }
        })
        .collect()
}

pub async fn detail(
    State(app): State<Arc<App>>,
    Path(handle): Path<String>,
) -> ApiResult<Json<Value>> {
    let state = app.state();
    let vehicle = handle
        .parse()
        .ok()
        .and_then(|h| state.vehicle(h))
        .ok_or_else(|| ApiError::not_found("this vehicle is not on the road any more"))?;
    let t = &state.timetable;
    let crowding = app.board.summary(&(vehicle.trip_id.clone(), vehicle.day), app.clock.now());
    let mut body =
        serde_json::to_value(views::vehicle(&state, vehicle)).map_err(ApiError::internal)?;
    body["crowding"] = json!(crowding);
    let route_type = t.routes.get(vehicle.route as usize).map_or(3, |r| r.kind);
    body["kind"] = json!(views::vehicle_kind(route_type));
    let key = (vehicle.trip_id.clone(), vehicle.day);
    body["body"] = json!(app.board.body(&key, app.clock.now()).view());
    body["feedTime"] = json!(state.feed_time);
    body["startDate"] = json!(format_day(vehicle.day));
    body["nextStops"] = json!(next_stops(&state, vehicle));
    let pattern = (vehicle.trip != NONE).then(|| t.pattern_of(vehicle.trip));
    body["directionId"] = json!(pattern.map(|p| p.direction));
    body["shape"] = json!(pattern.map(|p| encode_polyline(&t.shape(p.shape))));
    Ok(Json(body))
}
