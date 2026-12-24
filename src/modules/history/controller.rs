//! `/v1/history` and `/v1/history/range`.

use std::sync::Arc;

use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;

use super::dto::Params;
use super::film::send_frames;
use super::{response, service};
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Query};

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/history/range", get(range)).route("/v1/history", get(frames))
}

async fn range(State(app): State<Arc<App>>) -> Json<Value> {
    let (demo, film) = (app.config.is_demo(), app.config.history_film.name());
    Json(response::range(service::available(&app), demo, film))
}

async fn frames(
    State(app): State<Arc<App>>,
    client: Client,
    Query(params): Query<Params>,
) -> ApiResult<Response> {
    let query = service::film(&app, &client, &params)?;
    send_frames(app, client, query).await
}
