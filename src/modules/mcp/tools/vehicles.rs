//! `live_vehicles` and `network_status`.

use serde_json::{Value, json};

use super::super::dto::{LiveVehicles, Nothing, arguments, point};
use super::super::model::ToolResult;
use super::super::text::{local_time, minutes, name};
use super::{answer, items, mistake, plain};
use crate::app::App;
use crate::core::geo::distance;
use crate::modules::{alerts, carriers, open_data, vehicles};

/// Neither the speed nor the trip: a vehicle has one driver.
fn vehicle(app: &App, view: &Value, meters: Option<f64>) -> Value {
    let state = app.state();
    let t = &state.timetable;
    let line = view["routeId"].as_str().and_then(|id| t.find_route(id));
    let line = line.map(|index| name(t.text(t.routes[index as usize].short_name)));
    let degrees = |field: &str| view[field].as_f64().unwrap_or_default();
    json!({
        "line": line,
        "lineId": view["routeId"],
        "carrier": view["carrierId"],
        "kind": view["kind"],
        "destination": view["headsign"].as_str().map(name),
        "point": format!("{:.4},{:.4}", degrees("lat"), degrees("lon")),
        "delayMinutes": view["delay"].as_i64().map(|delay| minutes(delay as i32)),
        "estimated": view["estimated"],
        "stale": view["stale"],
        "meters": meters.map(|m| (m / 10.0).round() * 10.0),
    })
}

pub fn live_vehicles(app: &App, given: Value) -> ToolResult {
    let wanted: LiveVehicles = arguments(given)?;
    if wanted.line_id.is_none() && wanted.near.is_none() {
        return Err(mistake("give lineId, near or both; network_status counts them all"));
    }
    if wanted.line_id.as_ref().is_some_and(|id| app.state().timetable.find_route(id).is_none()) {
        return Err(mistake("unknown lineId: get one from line_info"));
    }
    let center = match &wanted.near {
        None => None,
        Some(text) => Some(point(text).ok_or_else(|| mistake("near must be \"lat,lon\""))?),
    };
    let radius = wanted.radius_meters.unwrap_or(1_000.0);
    if !(100.0..=5_000.0).contains(&radius) {
        return Err(mistake("radiusMeters must be 100 to 5000"));
    }
    let filter = serde_json::from_value(json!({"routes": wanted.line_id}));
    let filter = filter.map_err(|_| mistake("invalid arguments"))?;
    let found = vehicles::service::list(app, &filter)?;
    let mut near: Vec<_> = found
        .items
        .iter()
        .filter_map(|v| match center {
            None => Some((None, v)),
            Some((lat, lon)) => {
                let meters = distance(lat, lon, v.lat, v.lon);
                (meters <= radius).then_some((Some(meters), v))
            }
        })
        .collect();
    near.sort_by(|a, b| a.0.unwrap_or(0.0).total_cmp(&b.0.unwrap_or(0.0)));
    let limit = wanted.limit.unwrap_or(20).clamp(1, 50);
    let shown = near
        .iter()
        .take(limit)
        .map(|(meters, v)| -> ToolResult { Ok(vehicle(app, &plain(v)?, *meters)) });
    let shown = shown.collect::<Result<Vec<_>, _>>()?;
    Ok(answer(
        app,
        json!({"vehicles": shown, "total": near.len(), "feedTime": local_time(found.feed_time)}),
    ))
}

pub fn network_status(app: &App, given: Value) -> ToolResult {
    let Nothing {} = arguments(given)?;
    let now = plain(open_data::service::stats(app))?;
    let mut feeds = Vec::new();
    for profile in app.carriers.iter().map(|c| c.profile()) {
        let status = plain(carriers::service::status(app, profile.id)?)?;
        let fresh = items(&status["feeds"]).iter().filter(|f| f["kind"] != "alerts");
        feeds.push(json!({
            "carrier": profile.id,
            "name": profile.name,
            "vehicles": status["vehicles"],
            "upToDate": fresh.clone().count() > 0 && fresh.clone().all(|f| f["fresh"] == true),
        }));
    }
    let filter = serde_json::from_value(json!({"limit": 1}));
    let filter = filter.map_err(|_| mistake("invalid arguments"))?;
    let has_alerts = !plain(alerts::service::list(app, &filter)?)?["items"][0].is_null();
    Ok(answer(
        app,
        json!({
            "vehicles": now["vehicles"],
            "withKnownDelay": now["measured"],
            "onTime": now["onTime"],
            "late": now["late"],
            "early": now["early"],
            "onTimeMeansSecondsLateAtMost": now["onTimeDefinitionSeconds"],
            "cancelledTripsToday": now["cancelledTrips"],
            "activeLines": now["activeRoutes"],
            "hasAlerts": has_alerts,
            "carriers": feeds,
        }),
    ))
}
