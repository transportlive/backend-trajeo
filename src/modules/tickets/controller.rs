//! `/v1/carriers/{id}/tickets`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;

use super::{response, service};
use crate::app::App;
use crate::core::http::ApiResult;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/carriers/{id}/tickets", get(options))
}

async fn options(State(app): State<Arc<App>>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    Ok(Json(response::options(&service::options(&app, &id)?)))
}
