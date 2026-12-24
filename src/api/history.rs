use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use super::error::{ApiError, ApiResult};
use super::extract::{Client, Query, parse_bbox, parse_ids};
use super::large;
use crate::app::App;
use crate::config::Film;
use crate::history::recorder::{MAX_RANGE, RangeQuery, STEP_SECONDS};
use crate::ratelimit::Rule;

/// Bounds that respect the retention period even before the next purge, and the
/// delay that keeps the history apart from the live map.
pub fn available(app: &App) -> Option<(i64, i64)> {
    let now = app.clock.now();
    let (from, to) = app.history.range()?;
    let range = (
        from.max(now - app.config.history_days * 86_400),
        to.min(now - app.config.history_delay_minutes * 60),
    );
    (range.0 <= range.1).then_some(range)
}

pub async fn range(State(app): State<Arc<App>>) -> Json<Value> {
    let range = available(&app);
    Json(json!({
        "from": range.map(|r| r.0),
        "to": range.map(|r| r.1),
        "stepSeconds": STEP_SECONDS,
        "demo": app.config.is_demo(),
        "film": app.config.history_film.name(),
    }))
}

#[derive(Deserialize)]
pub struct Params {
    from: i64,
    to: i64,
    step: Option<i64>,
    bbox: Option<String>,
    routes: Option<String>,
}

pub async fn frames(
    State(app): State<Arc<App>>,
    client: Client,
    Query(params): Query<Params>,
) -> ApiResult<Response> {
    if app.config.history_film == Film::None {
        return Err(ApiError::not_found("the replay of the map is turned off"));
    }
    client.check(&app, Rule::History)?;
    if params.to < params.from || params.to.saturating_sub(params.from) > MAX_RANGE {
        return Err(ApiError::bad_request("the range must be between 0 and 30 minutes"));
    }
    let mut query = RangeQuery {
        from: params.from,
        to: params.to,
        step: params.step.unwrap_or(1).clamp(1, MAX_RANGE),
        bbox: parse_bbox(params.bbox.as_deref())?,
        circle: None,
        routes: parse_ids(params.routes.as_deref())?,
    };
    let Some((oldest, newest)) = available(&app) else {
        return Err(ApiError::not_found("nothing recorded yet"));
    };
    // May leave nothing: the answer is then empty.
    query.from = query.from.max(oldest);
    query.to = query.to.min(newest);
    send_frames(app, client, query).await
}

/// More than half an hour of the whole network at its busiest.
const LARGEST: usize = 4 << 20;

/// Takes its room before building the answer: what waits then costs nothing.
pub async fn send_frames(app: Arc<App>, client: Client, query: RangeQuery) -> ApiResult<Response> {
    let place = large::reserve(&app, &client, LARGEST).await?;
    let shared = app.clone();
    let work = move || shared.history.query(&shared.state().timetable, &query);
    let bytes = app.bulk_slots.run(work).await?.map_err(ApiError::internal)?;
    let size = bytes.len();
    let response = ([(CONTENT_TYPE, "application/octet-stream")], bytes).into_response();
    Ok(large::with_place(response, place, size))
}
