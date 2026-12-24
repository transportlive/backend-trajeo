//! Addresses, streets, towns and stops found together.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::dto::Search;
use super::response::Place;
use super::stops::search_stops;
use crate::app::App;
use crate::core::geo::distance;
use crate::core::http::extract::{Client, Position};
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::limits::rate::Rule;
use crate::timetable::Timetable;

/// Farther than this from any known address, a point has none.
const REVERSE_METERS: f64 = 250.0;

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

pub async fn search(app: &Arc<App>, client: &Client, body: Search) -> ApiResult<Vec<Place>> {
    client.check(app, Rule::Geocode)?;
    let (near, limit) = body.check()?;
    let shared = app.clone();
    app.address_slots
        .try_run(PATIENCE, move |_: &AtomicBool| -> ApiResult<Vec<Place>> {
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
        .await?
        .ok_or_else(ApiError::busy)?
}

pub async fn reverse(app: &Arc<App>, client: &Client, at: Position) -> ApiResult<Option<Place>> {
    client.check(app, Rule::Geocode)?;
    let Position { lat, lon } = at.check()?;
    let shared = app.clone();
    app.address_slots
        .try_run(PATIENCE, move |_: &AtomicBool| -> ApiResult<Option<Place>> {
            let index = shared.addresses.get().ok_or_else(unavailable)?;
            let hit = index.reverse(lat, lon, REVERSE_METERS).map_err(ApiError::internal)?;
            Ok(hit.filter(|h| distance(lat, lon, h.lat, h.lon) <= REVERSE_METERS).map(Place::from))
        })
        .await?
        .ok_or_else(ApiError::busy)?
}
