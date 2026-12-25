//! `/v1/alerts`, `/v1/alerts/{id}` and `/v1/disruptions`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};

use super::dto::{AlertFilter, Language, RouteChoice};
use super::response::{AlertList, AlertView, DisruptionList};
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::Query;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/alerts", get(list))
        .route("/v1/alerts/{id}", get(one))
        .route("/v1/disruptions", get(disruptions))
}

async fn list(
    State(app): State<Arc<App>>,
    Query(filter): Query<AlertFilter>,
) -> ApiResult<Json<AlertList>> {
    service::list(&app, &filter).map(Json)
}

async fn one(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(language): Query<Language>,
) -> ApiResult<Json<AlertView>> {
    service::one(&app, &id, language.code()).map(Json)
}

async fn disruptions(
    State(app): State<Arc<App>>,
    Query(choice): Query<RouteChoice>,
) -> ApiResult<Json<DisruptionList>> {
    Ok(Json(service::disruptions(&app, &choice.ids()?)))
}
