//! `line_info` and `alerts`.

use std::sync::Arc;

use serde_json::{Value, json};

use super::super::dto::{Alerts, LineInfo, arguments};
use super::super::model::ToolResult;
use super::super::text::{clean, name};
use super::{answer, at, items, mistake, plain};
use crate::app::App;
use crate::carriers::selection::Selection;
use crate::core::http::extract::Client;
use crate::modules::{alerts, network};

const MAX_TEXT: usize = 600;
const MAX_IDS: usize = 10;
const MAX_STOPS: usize = 60;
const MAX_DIRECTIONS: usize = 2;

fn line(view: &Value) -> Value {
    json!({
        "lineId": view["id"],
        "number": view["shortName"].as_str().map(name),
        "name": view["longName"].as_str().map(name),
        "carrier": view["carrierId"],
        "kind": view["kind"],
        "area": view["area"],
    })
}

fn alert(view: &Value) -> Value {
    let text = |field: &str, most| clean(view[field].as_str().unwrap_or_default(), most);
    let ids =
        |field: &str| -> Vec<Value> { items(&view[field]).iter().take(MAX_IDS).cloned().collect() };
    let period = items(&view["periods"]).first();
    json!({
        "carrier": view["carrierId"],
        "header": text("header", 200),
        "description": text("description", MAX_TEXT),
        "from": period.and_then(|p| at(&p["start"])),
        "until": period.and_then(|p| at(&p["end"])),
        "lineIds": ids("routeIds"),
        "lineCount": items(&view["routeIds"]).len(),
        "stopIds": ids("stopIds"),
        "stopCount": items(&view["stopIds"]).len(),
        "url": view["url"].as_str().filter(|url| url.len() <= 300),
    })
}

pub async fn line_info(app: &Arc<App>, client: &Client, given: Value) -> ToolResult {
    let wanted: LineInfo = arguments(given)?;
    match (&wanted.line_id, &wanted.query) {
        (Some(id), None) => details(app, id),
        (None, Some(query)) if query.chars().count() <= 200 => {
            let selection = Selection::new(&app.carriers, &wanted.carriers, &[])?;
            let found = network::service::search(app, client, query, selection).await?;
            let found = plain(found.routes)?;
            let lines: Vec<Value> = items(&found).iter().take(10).map(line).collect();
            Ok(answer(app, json!({"lines": lines})))
        }
        _ => Err(mistake("give either lineId, or query (at most 200 characters)")),
    }
}

fn details(app: &App, id: &str) -> ToolResult {
    if app.state().timetable.find_route(id).is_none() {
        return Err(mistake("unknown lineId: search with query first"));
    }
    let found = plain(network::service::route(app, id, "fr")?)?;
    let direction = |view: &Value| {
        let stops = items(&view["stops"]);
        let kept = stops.iter().take(MAX_STOPS);
        let kept = kept.map(|s| json!([s["id"], s["name"].as_str().map(name)]));
        json!({
            "destination": view["headsign"].as_str().map(name),
            "stopCount": stops.len(),
            "stops": kept.collect::<Vec<_>>(),
        })
    };
    let directions = items(&found["directions"]).iter().take(MAX_DIRECTIONS).map(direction);
    let alerts = items(&found["alerts"]);
    Ok(answer(
        app,
        json!({
            "line": line(&found["route"]),
            "vehiclesOnTheRoad": found["liveVehicles"],
            "directions": directions.collect::<Vec<_>>(),
            "alertCount": alerts.len(),
            "alerts": alerts.iter().take(3).map(alert).collect::<Vec<_>>(),
        }),
    ))
}

pub fn service_alerts(app: &App, given: Value) -> ToolResult {
    let wanted: Alerts = arguments(given)?;
    if wanted.line_id.as_ref().is_some_and(|id| app.state().timetable.find_route(id).is_none()) {
        return Err(mistake("unknown lineId: get one from line_info"));
    }
    let limit = wanted.limit.unwrap_or(10).clamp(1, 20);
    let filter = json!({
        "routeId": wanted.line_id,
        "stopId": wanted.stop_id,
        "carriers": wanted.carrier,
        "state": if wanted.upcoming { "upcoming" } else { "active" },
        "lang": wanted.language,
        "limit": limit,
    });
    let filter = serde_json::from_value(filter).map_err(|_| mistake("invalid arguments"))?;
    let found = plain(alerts::service::list(app, &filter)?)?;
    let shown: Vec<Value> = items(&found["items"]).iter().map(alert).collect();
    let more = !found["nextCursor"].is_null();
    Ok(answer(app, json!({"alerts": shown, "more": more})))
}
