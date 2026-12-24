//! `/v1/open/*`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use super::dto::dataset_id;
use super::response::LiveStats;
use super::service;
use crate::app::App;
use crate::core::http::extract::Client;
use crate::core::http::{ApiResult, large};
use crate::core::limits::rate::Rule;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/open/stats", get(stats))
        .route("/v1/open/datasets", get(datasets))
        .route("/v1/open/datasets/{file}", get(download))
}

async fn stats(State(app): State<Arc<App>>) -> Json<LiveStats> {
    Json(service::stats(&app))
}

async fn datasets(State(app): State<Arc<App>>) -> ApiResult<Json<Value>> {
    Ok(Json(json!({"items": service::datasets(&app).await?})))
}

async fn download(
    State(app): State<Arc<App>>,
    client: Client,
    Path(file): Path<String>,
) -> ApiResult<Response> {
    client.check(&app, Rule::Download)?;
    let (path, size) = service::file(&app, dataset_id(&file)?.to_owned()).await?;
    let headers = [
        (CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
        (CONTENT_DISPOSITION, format!("attachment; filename=\"{file}\"")),
        (CACHE_CONTROL, "public, max-age=600".to_owned()),
    ];
    large::send(&app, &client, size, headers, move || Ok(std::fs::read(path)?.into())).await
}
