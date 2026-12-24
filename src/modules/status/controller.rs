//! `/v1/config`, `/v1/openapi.json`, `/healthz` and `/readyz`.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};

use super::response::{Readiness, ServerConfig};
use super::{openapi, service};
use crate::app::App;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/config", get(config)).route("/v1/openapi.json", get(openapi::document))
}

/// Apart from the others: probes skip limits and logs.
pub fn probes() -> Router<Arc<App>> {
    Router::new().route("/healthz", get(async || "ok")).route("/readyz", get(readyz))
}

async fn config(State(app): State<Arc<App>>) -> Json<ServerConfig> {
    Json(service::config(&app))
}

async fn readyz(State(app): State<Arc<App>>) -> (StatusCode, Json<Readiness>) {
    let (is_ready, body) = service::readiness(&app);
    (if is_ready { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE }, Json(body))
}
