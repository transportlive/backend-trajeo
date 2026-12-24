//! `plan_trip`.

use std::sync::Arc;

use serde_json::{Value, json};

use super::super::dto::{PlanTrip, arguments, point};
use super::super::model::{ToolError, ToolResult};
use super::super::text::{minutes, name, parse_time};
use super::{answer, at, items, mistake};
use crate::app::App;
use crate::core::http::extract::Client;
use crate::modules::planner::service::plan;

const MAX_JOURNEYS: usize = 3;

fn place(app: &App, text: &str) -> Result<Value, ToolError> {
    if let Some((lat, lon)) = point(text) {
        return Ok(json!({"lat": lat, "lon": lon}));
    }
    let state = app.state();
    let t = &state.timetable;
    let Some(stop) = t.find_stop(text) else {
        return Err(mistake(
            "from and to are a stop id from find_stop, or \"lat,lon\" from find_place",
        ));
    };
    let stop = &t.stops[stop as usize];
    Ok(json!({"lat": stop.lat(), "lon": stop.lon()}))
}

fn end(view: &Value) -> Value {
    json!({
        "name": view["name"].as_str().map(name),
        "stopId": view["stopId"],
        "platform": view["platform"].as_str().map(name),
    })
}

fn leg(app: &App, view: &Value) -> Value {
    let (from, to) = (end(&view["from"]), end(&view["to"]));
    let times = (at(&view["departure"]), at(&view["arrival"]));
    if view["mode"] == "walk" {
        return json!({"mode": "walk", "from": from, "to": to, "departure": times.0,
            "arrival": times.1, "meters": view["walkMeters"]});
    }
    let state = app.state();
    let t = &state.timetable;
    let line = view["routeId"].as_str().and_then(|id| t.find_route(id));
    let line = line.map(|index| name(t.text(t.routes[index as usize].short_name)));
    json!({
        "mode": view["mode"],
        "carrier": view["carrierId"],
        "line": line,
        "lineId": view["routeId"],
        "destination": view["headsign"].as_str().map(name),
        "from": from,
        "to": to,
        "departure": times.0,
        "arrival": times.1,
        "delayMinutes": view["delay"].as_i64().map(|delay| minutes(delay as i32)),
        "stops": items(&view["stops"]).len(),
    })
}

pub async fn plan_trip(app: &Arc<App>, client: &Client, given: Value) -> ToolResult {
    let wanted: PlanTrip = arguments(given)?;
    let time = match &wanted.time {
        None => None,
        Some(text) => {
            Some(parse_time(text).ok_or_else(|| mistake("time must be like 2027-03-05T08:30"))?)
        }
    };
    let body = json!({
        "from": place(app, &wanted.from)?,
        "to": place(app, &wanted.to)?,
        "time": time,
        "arriveBy": wanted.arrive_by,
        "maxWalkMeters": wanted.max_walk_meters,
        "carriers": wanted.carriers,
        "kinds": wanted.kinds,
    });
    let body = serde_json::from_value(body).map_err(|_| mistake("invalid arguments"))?;
    let found = plan(app, client, body).await?;
    let journey = |view: &Value| {
        let seconds = view["arrival"].as_i64().zip(view["departure"].as_i64());
        json!({
            "departure": at(&view["departure"]),
            "arrival": at(&view["arrival"]),
            "durationMinutes": seconds.map(|(end, start)| minutes((end - start) as i32)),
            "transfers": view["transfers"],
            "walkMeters": view["walkMeters"],
            "legs": items(&view["legs"]).iter().map(|l| leg(app, l)).collect::<Vec<_>>(),
        })
    };
    let journeys: Vec<Value> =
        items(&found["itineraries"]).iter().take(MAX_JOURNEYS).map(journey).collect();
    let mut value = json!({"journeys": journeys, "walksEstimated": true});
    if journeys.is_empty() {
        value["hint"] = json!("no journey found: try another time or a longer walk");
    }
    Ok(answer(app, value))
}
