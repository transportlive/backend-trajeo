//! `/v1/vehicles`, and `/v1/live` for the socket.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use super::dto::Filter;
use super::response::VehicleList;
use super::{service, socket};
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::Query;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/vehicles", get(list)).route("/v1/vehicles/{handle}", get(detail))
}

/// Apart from the others: no timeout and no compression.
pub fn socket() -> Router<Arc<App>> {
    Router::new().route("/v1/live", get(socket::live))
}

async fn list(
    State(app): State<Arc<App>>,
    Query(filter): Query<Filter>,
) -> ApiResult<Json<VehicleList>> {
    service::list(&app, &filter).map(Json)
}

async fn detail(
    State(app): State<Arc<App>>,
    Path(handle): Path<String>,
) -> ApiResult<Json<impl Serialize>> {
    service::detail(&app, &handle).map(Json)
}
