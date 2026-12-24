//! `/v1/me/devices`.

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;

use super::dto::DeviceBody;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::Json;
use crate::modules::accounts::extract::{Auth, AuthSession};

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/me/devices", post(add).delete(remove))
}

async fn add(
    State(app): State<Arc<App>>,
    asked: AuthSession,
    Json(body): Json<DeviceBody>,
) -> ApiResult<StatusCode> {
    service::add_device(&app, asked, body.check()?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<DeviceBody>,
) -> ApiResult<StatusCode> {
    service::delete_device(&app, user.id, body.push_token).await?;
    Ok(StatusCode::NO_CONTENT)
}
