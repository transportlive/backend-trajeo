//! `/v1/carriers`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;

use super::response::CarrierStatus;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::cached::cached;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/carriers", get(list)).route("/v1/carriers/{id}", get(status))
}

async fn list(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    let body = json!({"items": service::list(&app)});
    cached(&headers, &service::tag(&body.to_string()), || body)
}

async fn status(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<Json<CarrierStatus>> {
    service::status(&app, &id).map(Json)
}
