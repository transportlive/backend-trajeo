//! Reads the live state.

use serde::Serialize;

use super::dto::Filter;
use super::model::{LiveState, LiveVehicle, Outlook};
use super::response::{NextStop, VehicleDetail, VehicleList, VehicleView};
use crate::app::App;
use crate::carriers::selection::{Selection, vehicle_kind};
use crate::core::clock::real_now;
use crate::core::geo::encode_polyline;
use crate::core::http::extract::{parse_bbox, parse_ids};
use crate::core::http::{ApiError, ApiResult};
use crate::core::time::format_day;
use crate::timetable::model::NONE;

/// Route type of a vehicle whose line is unknown.
const BUS_ROUTE: u32 = 3;

/// `crowding`: the level alone in a list, everything that is known in a detail.
pub fn vehicle_view<C>(state: &LiveState, v: &LiveVehicle, crowding: C) -> VehicleView<C> {
    let t = &state.timetable;
    VehicleView {
        handle: v.handle,
        carrier_id: v.carrier,
        kind: vehicle_kind(t.routes.get(v.route as usize).map_or(BUS_ROUTE, |r| r.kind)),
        estimated: v.is_estimated(),
        route_id: t.route_id(v.route),
        trip_id: v.published_trip().map(str::to_owned),
        headsign: (v.trip != NONE).then(|| t.text(t.trips[v.trip as usize].headsign).to_owned()),
        lat: v.lat(),
        lon: v.lon(),
        bearing: v.bearing,
        speed_kmh: v.speed_kmh,
        delay: v.delay,
        crowding,
        at_stop: v.at_stop,
        stale: v.stale,
        position_time: v.time,
    }
}

pub fn list(app: &App, filter: &Filter) -> ApiResult<VehicleList> {
    let bbox = parse_bbox(filter.bbox.as_deref())?;
    let (carriers, kinds) =
        (parse_ids(filter.carriers.as_deref())?, parse_ids(filter.kinds.as_deref())?);
    let selection = Selection::new(&app.carriers, &carriers, &kinds)?;
    app.pulse.look(&selection, real_now());
    let state = app.state();
    let routes = state.timetable.route_set(&parse_ids(filter.routes.as_deref())?);
    let items = state
        .vehicles
        .iter()
        .filter(|v| bbox.is_none_or(|b| b.contains(v.lat(), v.lon())))
        .filter(|v| routes.as_ref().is_none_or(|r| r.contains(&v.route)))
        .filter(|v| v.is_in(&state.timetable, &selection))
        .map(|v| vehicle_view(&state, v, v.crowding))
        .collect();
    Ok(VehicleList { feed_time: state.feed_time, items })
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

pub fn detail(app: &App, handle: &str) -> ApiResult<impl Serialize + use<>> {
    let state = app.state();
    let vehicle = handle
        .parse()
        .ok()
        .and_then(|h| state.vehicle(h))
        .ok_or_else(|| ApiError::not_found("this vehicle is not on the road any more"))?;
    let t = &state.timetable;
    let (key, now) = ((vehicle.trip_id.clone(), vehicle.day), app.clock.now());
    let pattern = (vehicle.trip != NONE).then(|| t.pattern_of(vehicle.trip));
    let shape = pattern.and_then(|p| t.published_shape(p));
    Ok(VehicleDetail {
        vehicle: vehicle_view(&state, vehicle, app.board.summary(&key, now)),
        body: app.board.body(&key, now).view(),
        feed_time: state.feed_time,
        start_date: format_day(vehicle.day),
        next_stops: next_stops(&state, vehicle),
        direction_id: pattern.map(|p| p.direction),
        shape: shape.map(|line| encode_polyline(&line)),
    })
}
