//! `GET /v1/me/export` and `DELETE /v1/me`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{delete, get};
use serde::Serialize;

use super::dto::Deletion;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Json};
use crate::modules::accounts::extract::Auth;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/me/export", get(export)).route("/v1/me", delete(erase))
}

async fn export(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<impl Serialize>> {
    service::export(&app, user).await.map(Body)
}

async fn erase(
    State(app): State<Arc<App>>,
    client: Client,
    Auth(user): Auth,
    Json(body): Json<Deletion>,
) -> ApiResult<StatusCode> {
    service::delete(&app, &client, user, body.current_password).await?;
    Ok(StatusCode::NO_CONTENT)
}
