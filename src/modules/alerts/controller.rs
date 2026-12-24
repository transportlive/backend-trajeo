//! `/v1/alerts`.

use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;

use super::dto::AlertFilter;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::Query;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/alerts", get(list))
}

async fn list(
    State(app): State<Arc<App>>,
    Query(filter): Query<AlertFilter>,
) -> ApiResult<Json<Value>> {
    service::list(&app, &filter).map(Json)
}
