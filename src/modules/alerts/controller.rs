//! `/v1/alerts` and `/v1/alerts/{id}`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};

use super::dto::{AlertFilter, Language};
use super::response::{AlertList, AlertView};
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::Query;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/alerts", get(list)).route("/v1/alerts/{id}", get(one))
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
