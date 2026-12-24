//! `/v1/stops/{id}/departures`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;

use super::dto::Limit;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::Query;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/stops/{id}/departures", get(list))
}

async fn list(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<Limit>,
) -> ApiResult<Json<Value>> {
    service::list(&app, &id, query.get()).map(Json)
}
