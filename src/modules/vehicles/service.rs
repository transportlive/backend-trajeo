//! Reads the live state.

use serde_json::{Value, json};

use super::dto::Filter;
use super::model::{LiveState, LiveVehicle, Outlook};
use super::response::{NextStop, VehicleView};
use crate::app::App;
use crate::core::geo::encode_polyline;
use crate::core::http::extract::{parse_bbox, parse_ids};
use crate::core::http::{ApiError, ApiResult};
use crate::core::time::format_day;
use crate::modules::network::model::{Selection, vehicle_kind};
use crate::modules::network::service::{route_id, route_set};
use crate::timetable::model::NONE;

/// Route type of a vehicle whose line is unknown.
const BUS_ROUTE: u32 = 3;

pub fn vehicle_view(state: &LiveState, v: &LiveVehicle) -> VehicleView {
    let t = &state.timetable;
    VehicleView {
        handle: v.handle,
        carrier_id: v.carrier,
        kind: vehicle_kind(t.routes.get(v.route as usize).map_or(BUS_ROUTE, |r| r.kind)),
        estimated: v.is_estimated(),
        route_id: route_id(t, v.route),
        trip_id: v.published_trip().map(str::to_owned),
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

pub fn list(app: &App, filter: &Filter) -> ApiResult<Value> {
    let bbox = parse_bbox(filter.bbox.as_deref())?;
    let (carriers, kinds) =
        (parse_ids(filter.carriers.as_deref())?, parse_ids(filter.kinds.as_deref())?);
    let selection = Selection::new(&app.carriers, &carriers, &kinds)?;
    let state = app.state();
    let routes = route_set(&state.timetable, &parse_ids(filter.routes.as_deref())?);
    let items: Vec<_> = state
        .vehicles
        .iter()
        .filter(|v| bbox.is_none_or(|b| b.contains(v.lat(), v.lon())))
        .filter(|v| routes.as_ref().is_none_or(|r| r.contains(&v.route)))
        .filter(|v| v.is_in(&state.timetable, &selection))
        .map(|v| vehicle_view(&state, v))
        .collect();
    Ok(json!({"feedTime": state.feed_time, "items": items}))
}

fn next_stops(state: &LiveState, vehicle: &LiveVehicle) -> Vec<NextStop> {
    if vehicle.trip == NONE {
        return Vec::new();
    }
    let t = &state.timetable;
    let pattern = t.pattern_of(vehicle.trip);
    (vehicle.next..pattern.stop_count)
        .map(|position| {
            let served = state.stop_served(vehicle.trip, vehicle.day, position);
            let stop = &t.stops[served as usize];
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

pub fn detail(app: &App, handle: &str) -> ApiResult<Value> {
    let state = app.state();
    let vehicle = handle
        .parse()
        .ok()
        .and_then(|h| state.vehicle(h))
        .ok_or_else(|| ApiError::not_found("this vehicle is not on the road any more"))?;
    let t = &state.timetable;
    let crowding = app.board.summary(&(vehicle.trip_id.clone(), vehicle.day), app.clock.now());
    let mut body =
        serde_json::to_value(vehicle_view(&state, vehicle)).map_err(ApiError::internal)?;
    body["crowding"] = json!(crowding);
    let key = (vehicle.trip_id.clone(), vehicle.day);
    body["body"] = json!(app.board.body(&key, app.clock.now()).view());
    body["feedTime"] = json!(state.feed_time);
    body["startDate"] = json!(format_day(vehicle.day));
    body["nextStops"] = json!(next_stops(&state, vehicle));
    let pattern = (vehicle.trip != NONE).then(|| t.pattern_of(vehicle.trip));
    body["directionId"] = json!(pattern.map(|p| p.direction));
    body["shape"] =
        json!(pattern.and_then(|p| t.published_shape(p)).map(|line| encode_polyline(&line)));
    Ok(body)
}
