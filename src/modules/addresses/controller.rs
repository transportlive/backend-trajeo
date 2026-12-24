//! `/v1/geocode` and `/v1/geocode/reverse`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use serde_json::{Value, json};

use super::dto::Search;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Json, Position};

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/geocode", post(search)).route("/v1/geocode/reverse", post(reverse))
}

async fn search(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<Search>,
) -> ApiResult<Body<Value>> {
    let items = service::search(&app, &client, body).await?;
    Ok(Body(json!({ "items": items })))
}

async fn reverse(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<Position>,
) -> ApiResult<Body<Value>> {
    let item = service::reverse(&app, &client, body).await?;
    Ok(Body(json!({ "item": item })))
}
