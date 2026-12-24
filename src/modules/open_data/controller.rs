//! `/v1/open/*`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_ENCODING, CONTENT_TYPE, VARY,
};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use flate2::read::GzDecoder;
use serde_json::{Value, json};

use super::dto::dataset_id;
use super::response::LiveStats;
use super::service;
use crate::app::App;
use crate::core::http::cached::accepts_gzip;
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
    headers: HeaderMap,
    Path(file): Path<String>,
) -> ApiResult<Response> {
    client.check(&app, Rule::Download)?;
    let source = service::file(&app, dataset_id(&file)?.to_owned()).await?;
    let values = [
        (CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
        (CONTENT_DISPOSITION, format!("attachment; filename=\"{file}\"")),
        (CACHE_CONTROL, "public, max-age=600".to_owned()),
    ];
    // The file is kept compressed: almost everyone takes it as it is.
    if accepts_gzip(&headers) {
        let values = (values, [(CONTENT_ENCODING, "gzip"), (VARY, "accept-encoding")]);
        return large::stream(&app, &client, values, source).await;
    }
    large::stream(&app, &client, values, GzDecoder::new(source)).await
}
