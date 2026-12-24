//! `find_stop`, `find_place` and `next_departures`.

use std::sync::Arc;

use serde_json::{Value, json};

use super::super::dto::{FindPlace, FindStop, NextDepartures, arguments};
use super::super::model::ToolResult;
use super::super::text::{local_time, minutes, name};
use super::{answer, items, mistake, plain};
use crate::app::App;
use crate::carriers::selection::Selection;
use crate::core::http::extract::Client;
use crate::modules::network::service::{route_view, search, stop_view};
use crate::modules::{addresses, departures};

/// As much as the API gives before a line is picked out.
const ALL_DEPARTURES: usize = 100;
const MAX_QUERY: usize = 200;

pub async fn find_stop(app: &Arc<App>, client: &Client, given: Value) -> ToolResult {
    let wanted: FindStop = arguments(given)?;
    if wanted.query.chars().count() > MAX_QUERY {
        return Err(mistake("query must have at most 200 characters"));
    }
    let selection = Selection::new(&app.carriers, &wanted.carriers, &wanted.kinds)?;
    let found = search(app, client, &wanted.query, selection).await?;
    let limit = wanted.limit.unwrap_or(5).clamp(1, 20);
    let stops: Vec<Value> = found
        .stops
        .iter()
        .take(limit)
        .map(|stop| {
            json!({
                "stopId": stop.id,
                "name": name(&stop.name),
                "carrier": stop.carrier_id,
                "kinds": stop.kinds,
                "station": stop.kind == "station",
                "point": format!("{:.5},{:.5}", stop.lat, stop.lon),
            })
        })
        .collect();
    let mut value = json!({"stops": stops});
    if stops.is_empty() {
        value["hint"] = json!("no stop has this name: try fewer words, or find_place");
    }
    Ok(answer(app, value))
}

pub async fn find_place(app: &Arc<App>, client: &Client, given: Value) -> ToolResult {
    let wanted: FindPlace = arguments(given)?;
    let limit = wanted.limit.unwrap_or(5).clamp(1, 10);
    let body = json!({"query": wanted.query, "limit": limit});
    let body = serde_json::from_value(body).map_err(|_| mistake("invalid query"))?;
    let found = plain(addresses::service::search(app, client, body).await?)?;
    let view = |place: &Value| {
        let text = |field: &str| place[field].as_str().map(name);
        let degrees = |field: &str| place[field].as_f64().unwrap_or_default();
        json!({
            "kind": place["kind"],
            "label": text("label"),
            "postalCode": place["postalCode"],
            "municipality": text("municipality"),
            "stopId": place["stopId"],
            "point": format!("{:.5},{:.5}", degrees("lat"), degrees("lon")),
        })
    };
    let places: Vec<Value> = items(&found).iter().map(view).collect();
    let mut value = answer(app, json!({"places": places}));
    value["addressAttribution"] = json!("BeSt Address, SPF BOSA, SPW (ICAR), CC BY 4.0");
    Ok(value)
}

pub async fn next_departures(app: &Arc<App>, client: &Client, given: Value) -> ToolResult {
    let wanted: NextDepartures = arguments(given)?;
    let state = app.state();
    let t = &state.timetable;
    let Some(stop) = t.find_stop(&wanted.stop_id) else {
        return Err(mistake("unknown stopId: get one from find_stop"));
    };
    if wanted.line_id.as_ref().is_some_and(|id| t.find_route(id).is_none()) {
        return Err(mistake("unknown lineId: get one from line_info"));
    }
    let limit = wanted.limit.unwrap_or(8).clamp(1, 20);
    let read = if wanted.line_id.is_some() { ALL_DEPARTURES } else { limit };
    let list = departures::service::list(app, client, &wanted.stop_id, read).await?;
    let rows = list
        .items
        .iter()
        .filter(|d| wanted.line_id.as_ref().is_none_or(|id| *id == d.route_id))
        .take(limit)
        .map(|d| {
            let line = t.find_route(&d.route_id).map(|r| route_view(t, &app.carriers, r));
            let delay = d.expected.map(|time| minutes((time - d.scheduled) as i32));
            json!({
                "line": line.as_ref().map(|l| name(&l.short_name)),
                "lineId": d.route_id,
                "kind": line.map(|l| l.kind),
                "destination": name(&d.headsign),
                "platform": d.platform.as_deref().map(name),
                "scheduled": local_time(d.scheduled),
                "expected": d.expected.map(local_time),
                "delayMinutes": delay,
                "source": d.source,
                "cancelled": d.cancelled,
            })
        });
    let rows: Vec<Value> = rows.collect();
    let stop = stop_view(t, stop);
    let stop = json!({"stopId": stop.id, "name": name(&stop.name)});
    Ok(answer(app, json!({"stop": stop, "departures": rows})))
}
