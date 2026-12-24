//! `/v1/plan`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use serde_json::Value;

use super::dto::PlanBody;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Json};

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/plan", post(plan))
}

async fn plan(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<PlanBody>,
) -> ApiResult<Body<Value>> {
    service::plan(&app, &client, body).await.map(Body)
}
