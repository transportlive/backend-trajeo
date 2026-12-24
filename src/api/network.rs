use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::error::{ApiError, ApiResult};
use super::extract::{Client, Query, parse_bbox, parse_cursor};
use super::views::{self, AlertView};
use crate::app::App;
use crate::geo::encode_polyline;
use crate::gtfs::model::NO_PICKUP;
use crate::live::engine::{LiveState, Outlook};
use crate::ratelimit::Rule;
use crate::time::local_day;

pub async fn routes(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    let state = app.state();
    let t = &state.timetable;
    // The number changes with the shape of the answer.
    let etag = format!("\"{}-2\"", t.version);
    let known = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok());
    // Compression marks the tag as weak on the way out: compare without the mark.
    let matches = |tags: &str| {
        let plain = |tag: &str| tag.trim().trim_start_matches("W/").to_owned();
        tags.split(',').map(plain).any(|tag| tag == "*" || tag == etag)
    };
    let validators =
        [(header::ETAG, etag.clone()), (header::CACHE_CONTROL, "public, max-age=300".to_owned())];
    if known.is_some_and(matches) {
        return (StatusCode::NOT_MODIFIED, validators).into_response();
    }
    let items: Vec<_> = (0..t.routes.len() as u32).map(|i| views::route(t, i)).collect();
    (validators, Json(json!({"version": t.version, "items": items}))).into_response()
}

fn alerts_where(
    state: &LiveState,
    now: i64,
    language: &str,
    concerns: impl Fn(&crate::feed::parse::Alert) -> bool,
) -> Vec<AlertView> {
    state
        .alerts
        .iter()
        .filter(|a| a.is_active(now) && concerns(a))
        .map(|a| views::alert(a, language, now))
        .collect()
}

#[derive(Deserialize)]
pub struct Language {
    lang: Option<String>,
}

impl Language {
    fn get(&self) -> &str {
        self.lang.as_deref().unwrap_or("fr")
    }
}

pub async fn route(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(language): Query<Language>,
) -> ApiResult<Json<Value>> {
    let state = app.state();
    let t = &state.timetable;
    let index = t.find_route(&id).ok_or_else(|| ApiError::not_found("unknown route"))?;

    // The variant with the most trips stands for each direction.
    let mut main: HashMap<u32, u32> = HashMap::new();
    for (i, pattern) in t.patterns.iter().enumerate().filter(|(_, p)| p.route == index) {
        let best = main.entry(pattern.direction).or_insert(i as u32);
        let rank = |p: &crate::gtfs::model::Pattern| (p.trip_count, p.stop_count);
        if rank(pattern) > rank(&t.patterns[*best as usize]) {
            *best = i as u32;
        }
    }
    let mut directions: Vec<(u32, u32)> = main.into_iter().collect();
    directions.sort_unstable();
    let directions: Vec<Value> = directions
        .into_iter()
        .map(|(direction, pattern)| {
            let pattern = &t.patterns[pattern as usize];
            let stops: Vec<_> = (0..pattern.stop_count)
                .map(|position| {
                    let at = (pattern.first_stop + position) as usize;
                    let mut view = views::stop(t, t.pattern_stops[at]);
                    view.sequence = Some(u32::from(t.pattern_sequences[at]));
                    view
                })
                .collect();
            json!({
                "directionId": direction,
                "headsign": t.text(t.trips[pattern.first_trip as usize].headsign),
                "shape": encode_polyline(&t.shape(pattern.shape)),
                "stops": stops,
            })
        })
        .collect();
    let now = app.clock.now();
    Ok(Json(json!({
        "feedTime": state.feed_time,
        "route": views::route(t, index),
        "directions": directions,
        "alerts": alerts_where(&state, now, language.get(), |a| a.routes.contains(&id)),
        "liveVehicles": state.vehicles.iter().filter(|v| v.route == index).count(),
    })))
}

const MAX_STOPS: usize = 500;

#[derive(Deserialize)]
pub struct StopFilter {
    bbox: Option<String>,
    kinds: Option<String>,
}

pub async fn stops(
    State(app): State<Arc<App>>,
    Query(filter): Query<StopFilter>,
) -> ApiResult<Json<Value>> {
    let bbox = parse_bbox(filter.bbox.as_deref())?
        .ok_or_else(|| ApiError::bad_request("bbox is required"))?;
    let kinds = filter.kinds.as_deref().unwrap_or("stop,station");
    let wants = |kind: &str| kinds.split(',').any(|k| k.trim() == kind);
    let (platforms, stations) = (wants("stop"), wants("station"));
    if !platforms && !stations {
        return Err(ApiError::bad_request("kinds must be stop, station or both"));
    }
    let state = app.state();
    let t = &state.timetable;
    let mut found = (0..t.stops.len() as u32).filter(|&i| {
        let stop = &t.stops[i as usize];
        (if stop.is_station == 1 { stations } else { platforms })
            && bbox.contains(stop.lat(), stop.lon())
    });
    let items: Vec<_> = found.by_ref().take(MAX_STOPS).map(|i| views::stop(t, i)).collect();
    Ok(Json(json!({"items": items, "truncated": found.next().is_some()})))
}

/// The platforms behind an id: those of a station, or the stop itself.
fn platforms_of(state: &LiveState, id: &str) -> ApiResult<(u32, Vec<u32>)> {
    let t = &state.timetable;
    let index = t.find_stop(id).ok_or_else(|| ApiError::not_found("unknown stop"))?;
    let platforms = match t.platforms(index) {
        [] => vec![index],
        list => list.to_vec(),
    };
    Ok((index, platforms))
}

pub async fn stop(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(language): Query<Language>,
) -> ApiResult<Json<Value>> {
    let state = app.state();
    let t = &state.timetable;
    let (index, platforms) = platforms_of(&state, &id)?;
    let routes: BTreeSet<u32> = platforms
        .iter()
        .flat_map(|&p| t.stop_uses(p))
        .map(|u| t.patterns[u.pattern as usize].route)
        .collect();
    let ids: Vec<&str> =
        platforms.iter().chain([&index]).map(|&p| t.text(t.stops[p as usize].id)).collect();
    let concerns =
        |a: &crate::feed::parse::Alert| a.stops.iter().any(|s| ids.contains(&s.as_str()));
    Ok(Json(json!({
        "feedTime": state.feed_time,
        "stop": views::stop(t, index),
        "platforms": platforms.iter().map(|&p| views::stop(t, p)).collect::<Vec<_>>(),
        "routes": routes.into_iter().map(|r| views::route(t, r)).collect::<Vec<_>>(),
        "alerts": alerts_where(&state, app.clock.now(), language.get(), concerns),
    })))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Departure {
    route_id: String,
    trip_id: String,
    headsign: String,
    stop_id: String,
    scheduled: i64,
    expected: Option<i64>,
    cancelled: bool,
    live: bool,
    vehicle_handle: Option<u32>,
}

#[derive(Deserialize)]
pub struct Limit {
    limit: Option<usize>,
}

/// Cancelled departures stay visible for a moment after their time.
const KEEP_CANCELLED: i64 = 300;
/// Nobody waits longer than this for a late bus without realtime data.
const KEEP_SCHEDULED: i64 = 60;

fn next_departures(state: &LiveState, platforms: &[u32], now: i64, limit: usize) -> Vec<Departure> {
    let t = &state.timetable;
    let today = local_day(now);
    // Time to sort by, trip, day, position, delay.
    let mut found: Vec<(i64, u32, i32, u32, Option<i32>)> = Vec::new();
    for day in [today - 1, today, today + 1] {
        // Tomorrow matters only when today is not enough.
        if day > today && found.len() >= limit {
            break;
        }
        let trips = state.days.get(t, day);
        for &platform in platforms {
            for usage in t.stop_uses(platform) {
                let pattern = &t.patterns[usage.pattern as usize];
                let position = usage.position;
                let no_pickup =
                    t.pattern_rules[(pattern.first_stop + position) as usize] & NO_PICKUP != 0;
                if no_pickup || position + 1 == pattern.stop_count {
                    continue;
                }
                for &trip in trips.of(usage.pattern) {
                    let scheduled = state.departure(trip, day, position);
                    // At most 3 h late or 30 min early: skip the rest cheaply.
                    if scheduled < now - 10_800 {
                        continue;
                    }
                    let delay = match state.outlook(trip, day, position) {
                        Outlook::Passed => continue,
                        Outlook::Unknown => None,
                        Outlook::Delay(delay) => Some(delay),
                    };
                    let cancelled =
                        state.is_cancelled(trip, day) || state.is_skipped(trip, day, position);
                    let delay = delay.filter(|_| !cancelled);
                    let gone = if cancelled {
                        scheduled < now - KEEP_CANCELLED
                    } else if state.vehicle_of(trip, day).is_some() {
                        false
                    } else {
                        // Nobody sees this bus: past its time, it has left.
                        scheduled + i64::from(delay.unwrap_or(0)) < now - KEEP_SCHEDULED
                    };
                    if !gone {
                        let time = delay.map_or(scheduled, |d| (scheduled + i64::from(d)).max(now));
                        found.push((time, trip, day, position, delay));
                    }
                }
            }
        }
    }
    found.sort_unstable_by_key(|&(time, trip, ..)| (time, trip));
    found.truncate(limit);
    found
        .into_iter()
        .map(|(time, trip, day, position, delay)| {
            let pattern = t.pattern_of(trip);
            let vehicle = state.vehicle_of(trip, day);
            let cancelled = state.is_cancelled(trip, day) || state.is_skipped(trip, day, position);
            Departure {
                route_id: t.text(t.routes[pattern.route as usize].id).to_owned(),
                trip_id: t.trip_id(trip),
                headsign: t.text(t.trips[trip as usize].headsign).to_owned(),
                stop_id: t.text(t.stops[t.stop_at(pattern, position) as usize].id).to_owned(),
                scheduled: state.departure(trip, day, position),
                expected: delay.map(|_| time),
                cancelled,
                live: vehicle.is_some_and(|v| !v.stale),
                vehicle_handle: vehicle.map(|v| v.handle),
            }
        })
        .collect()
}

pub async fn departures(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<Limit>,
) -> ApiResult<Json<Value>> {
    let limit = query.limit.unwrap_or(20).clamp(1, 100);
    let state = app.state();
    let (_, platforms) = platforms_of(&state, &id)?;
    let items = next_departures(&state, &platforms, app.clock.now(), limit);
    Ok(Json(json!({"feedTime": state.feed_time, "items": items})))
}

#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    q: String,
}

pub async fn search(
    State(app): State<Arc<App>>,
    client: Client,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<Value>> {
    client.check(&app, Rule::Search)?;
    if query.q.len() > 100 {
        return Err(ApiError::bad_request("q is too long"));
    }
    let state = app.state();
    let t = &state.timetable;
    let found = crate::gtfs::search::search(t, &query.q, 20);
    Ok(Json(json!({
        "routes": found.routes.into_iter().map(|r| views::route(t, r)).collect::<Vec<_>>(),
        "stops": found.stops.into_iter().map(|s| views::stop(t, s)).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertFilter {
    route_id: Option<String>,
    stop_id: Option<String>,
    state: Option<String>,
    lang: Option<String>,
    cursor: Option<String>,
    limit: Option<usize>,
}

pub async fn alerts(
    State(app): State<Arc<App>>,
    Query(filter): Query<AlertFilter>,
) -> ApiResult<Json<Value>> {
    let state = app.state();
    let now = app.clock.now();
    let wanted: fn(&crate::feed::parse::Alert, i64) -> bool =
        match filter.state.as_deref().unwrap_or("active") {
            "active" => |a, now| a.is_active(now),
            "upcoming" => |a, now| a.is_upcoming(now),
            "all" => |_, _| true,
            _ => return Err(ApiError::bad_request("state must be active, upcoming or all")),
        };
    // An alert names platforms: a station stands for all of its own.
    let stops: Option<Vec<String>> = match &filter.stop_id {
        Some(id) => {
            let (index, platforms) = platforms_of(&state, id)?;
            let t = &state.timetable;
            let ids = platforms.into_iter().chain([index]);
            Some(ids.map(|s| t.text(t.stops[s as usize].id).to_owned()).collect())
        }
        None => None,
    };
    let offset = parse_cursor(filter.cursor.as_deref())? as usize;
    let limit = filter.limit.unwrap_or(100).clamp(1, 500);
    let language = filter.lang.as_deref().unwrap_or("fr");
    let mut matching: Vec<_> = state
        .alerts
        .iter()
        .filter(|a| wanted(a, now))
        .filter(|a| filter.route_id.as_ref().is_none_or(|r| a.routes.contains(r)))
        .filter(|a| stops.as_ref().is_none_or(|s| a.stops.iter().any(|x| s.contains(x))))
        .collect();
    // The latest news first.
    matching.sort_by_key(|a| (Reverse(a.active_since(now)), &a.id));
    let items: Vec<_> =
        matching.iter().skip(offset).take(limit).map(|a| views::alert(a, language, now)).collect();
    let next = (offset + items.len() < matching.len()).then(|| (offset + items.len()).to_string());
    Ok(Json(json!({"feedTime": state.alerts_time, "items": items, "nextCursor": next})))
}
