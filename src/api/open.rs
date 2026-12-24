use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use super::error::{ApiError, ApiResult};
use super::extract::Client;
use super::large;
use crate::app::App;
use crate::open::{ON_TIME_SECONDS, dataset_path, is_early, is_on_time};
use crate::ratelimit::Rule;
use crate::time::local_day;

pub async fn stats(State(app): State<Arc<App>>) -> Json<Value> {
    let state = app.state();
    let delays: Vec<i32> =
        state.vehicles.iter().filter(|v| !v.stale).filter_map(|v| v.delay).collect();
    let on_time = delays.iter().filter(|d| is_on_time(**d)).count();
    let early = delays.iter().filter(|d| is_early(**d)).count();
    let today = local_day(app.clock.now());
    let cancelled = state.trips.iter().filter(|((_, day), s)| s.cancelled && *day == today).count();
    let routes: HashSet<u32> = state.vehicles.iter().map(|v| v.route).collect();
    Json(json!({
        "feedTime": state.feed_time,
        "vehicles": state.vehicles.len(),
        "measured": delays.len(),
        "onTime": on_time,
        "late": delays.len() - on_time - early,
        "early": early,
        "onTimeDefinitionSeconds": ON_TIME_SECONDS,
        "cancelledTrips": cancelled,
        "activeRoutes": routes.len(),
    }))
}

pub async fn datasets(State(app): State<Arc<App>>) -> ApiResult<Json<Value>> {
    let (dir, attribution) = (app.open_dir(), format!("{} (données modifiées)", app.attribution()));
    let items =
        tokio::task::spawn_blocking(move || crate::open::datasets(&dir, &attribution)).await?;
    Ok(Json(json!({"items": items})))
}

pub async fn download(
    State(app): State<Arc<App>>,
    client: Client,
    Path(file): Path<String>,
) -> ApiResult<Response> {
    client.check(&app, Rule::Download)?;
    let path = file
        .strip_suffix(".csv")
        .and_then(|id| dataset_path(&app.open_dir(), id))
        .ok_or_else(|| ApiError::not_found("no such dataset"))?;
    let size = std::fs::metadata(&path).map_err(ApiError::internal)?.len() as usize;
    let place = large::reserve(&app, &client, size).await?;
    let bytes =
        app.bulk_slots.run(move || std::fs::read(path)).await?.map_err(ApiError::internal)?;
    let headers = [
        (CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
        (CONTENT_DISPOSITION, format!("attachment; filename=\"{file}\"")),
        (CACHE_CONTROL, "public, max-age=600".to_owned()),
    ];
    let size = bytes.len();
    Ok(large::with_place((headers, bytes).into_response(), place, size))
}
