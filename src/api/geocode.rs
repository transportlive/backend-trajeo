//! Address search. What someone types may be their home: it arrives in a body,
//! never in a URL, and nothing here writes it anywhere.

use std::collections::HashSet;
use std::sync::Arc;

use axum::Json as Body;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::error::{ApiError, ApiResult};
use super::extract::{Client, Json};
use crate::addresses::{Hit, Kind, search_stops};
use crate::app::App;
use crate::geo::distance;
use crate::gtfs::Timetable;
use crate::ratelimit::Rule;

const MAX_QUERY_CHARS: usize = 200;
const DEFAULT_LIMIT: usize = 8;
const MAX_LIMIT: usize = 20;
/// Farther than this from any known address, a point has none.
const REVERSE_METERS: f64 = 250.0;

#[derive(Clone, Copy, Deserialize)]
pub struct Position {
    pub lat: f64,
    pub lon: f64,
}

impl Position {
    pub fn check(self) -> ApiResult<Self> {
        let valid = (-90.0..=90.0).contains(&self.lat) && (-180.0..=180.0).contains(&self.lon);
        if valid { Ok(self) } else { Err(ApiError::bad_request("invalid coordinates")) }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Place {
    kind: &'static str,
    label: String,
    municipality: Option<String>,
    postal_code: Option<String>,
    lat: f64,
    lon: f64,
    stop_id: Option<String>,
}

impl From<Hit> for Place {
    fn from(hit: Hit) -> Self {
        Self {
            kind: match hit.kind {
                Kind::Address => "address",
                Kind::Street => "street",
                Kind::Place => "place",
            },
            label: hit.label,
            municipality: Some(hit.municipality),
            postal_code: Some(hit.postal_code),
            lat: hit.lat,
            lon: hit.lon,
            stop_id: None,
        }
    }
}

fn stop_place(t: &Timetable, index: u32) -> Place {
    let stop = &t.stops[index as usize];
    Place {
        kind: "stop",
        label: t.text(stop.name).to_owned(),
        municipality: None,
        postal_code: None,
        lat: stop.lat(),
        lon: stop.lon(),
        stop_id: Some(t.text(stop.id).to_owned()),
    }
}

fn unavailable() -> ApiError {
    ApiError::unavailable("address search is not installed on this server")
}

#[derive(Deserialize)]
pub struct Search {
    query: String,
    near: Option<Position>,
    limit: Option<usize>,
}

pub async fn search(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<Search>,
) -> ApiResult<Body<Value>> {
    client.check(&app, Rule::Geocode)?;
    if body.query.chars().count() > MAX_QUERY_CHARS {
        return Err(ApiError::bad_request("the query is too long"));
    }
    let near = body.near.map(Position::check).transpose()?.map(|p| (p.lat, p.lon));
    let limit = body.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let shared = app.clone();
    let items = app
        .address_slots
        .run(move || -> ApiResult<Vec<Place>> {
            let index = shared.addresses.get().ok_or_else(unavailable)?;
            if body.query.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
                return Ok(Vec::new());
            }
            let hits = index.search(&body.query, near, limit).map_err(ApiError::internal)?;
            let state = shared.state();
            let t = &state.timetable;
            let stops = search_stops(t, &body.query, near, limit);
            let mut seen: HashSet<(bool, String)> = HashSet::new();
            let mut new =
                |(_, p): &(u32, Place)| seen.insert((p.stop_id.is_some(), p.label.clone()));
            let mut all: Vec<(u32, Place)> =
                hits.into_iter().map(|h| (h.cost, h.into())).filter(&mut new).collect();
            let mut stops: Vec<(u32, Place)> =
                stops.iter().map(|s| (s.cost, stop_place(t, s.stop))).filter(&mut new).collect();
            // Neither kind crowds out the other: half of the list is kept for
            // addresses, a quarter for stops, when there are enough of them.
            stops.truncate(limit - all.len().min(limit / 2));
            all.truncate(limit - stops.len().min(limit / 4));
            all.append(&mut stops);
            all.sort_by_key(|(cost, _)| *cost);
            all.truncate(limit);
            Ok(all.into_iter().map(|(_, p)| p).collect())
        })
        .await??;
    Ok(Body(json!({ "items": items })))
}

pub async fn reverse(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<Position>,
) -> ApiResult<Body<Value>> {
    client.check(&app, Rule::Geocode)?;
    let Position { lat, lon } = body.check()?;
    let shared = app.clone();
    let item = app
        .address_slots
        .run(move || -> ApiResult<Option<Place>> {
            let index = shared.addresses.get().ok_or_else(unavailable)?;
            let hit = index.reverse(lat, lon, REVERSE_METERS).map_err(ApiError::internal)?;
            Ok(hit.filter(|h| distance(lat, lon, h.lat, h.lon) <= REVERSE_METERS).map(Place::from))
        })
        .await??;
    Ok(Body(json!({ "item": item })))
}
