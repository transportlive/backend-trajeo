//! `/v1/stops/{id}/departures`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};

use super::dto::Limit;
use super::response::DepartureList;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Query};

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/stops/{id}/departures", get(list))
}

async fn list(
    State(app): State<Arc<App>>,
    client: Client,
    Path(id): Path<String>,
    Query(query): Query<Limit>,
) -> ApiResult<Json<DepartureList>> {
    service::list(&app, &client, &id, query.get()).await.map(Json)
}
