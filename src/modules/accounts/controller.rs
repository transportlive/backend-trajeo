//! `/v1/auth/*`, `/v1/me` and `/v1/me/export`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use serde_json::Value;

use super::dto::{Credentials, Deletion, RefreshBody, Registration, UserPatch};
use super::extract::Auth;
use super::response::UserView;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, DeviceId, Json};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/auth/register", post(register))
        .route("/v1/auth/login", post(login))
        .route("/v1/auth/refresh", post(refresh))
        .route("/v1/auth/logout", post(logout))
        .route("/v1/me", get(me).patch(update).delete(delete))
        .route("/v1/me/export", get(export))
}

async fn register(
    State(app): State<Arc<App>>,
    client: Client,
    device: DeviceId,
    Json(body): Json<Registration>,
) -> ApiResult<(StatusCode, Body<Value>)> {
    let session = service::register(&app, &client, device, body).await?;
    Ok((StatusCode::CREATED, Body(session)))
}

async fn login(
    State(app): State<Arc<App>>,
    client: Client,
    device: DeviceId,
    Json(body): Json<Credentials>,
) -> ApiResult<Body<Value>> {
    service::login(&app, &client, device, body).await.map(Body)
}

async fn refresh(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<RefreshBody>,
) -> ApiResult<Body<Value>> {
    service::refresh(&app, &client, &body.refresh_token).await.map(Body)
}

async fn logout(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<RefreshBody>,
) -> ApiResult<StatusCode> {
    service::logout(&app, &client, &body.refresh_token).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn me(Auth(user): Auth) -> Body<UserView> {
    Body(UserView::from(&user))
}

async fn update(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    client: Client,
    Json(body): Json<UserPatch>,
) -> ApiResult<Body<Value>> {
    service::update(&app, &client, user, body).await.map(Body)
}

async fn delete(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<Deletion>,
) -> ApiResult<StatusCode> {
    service::delete(&app, user, body.current_password).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn export(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    service::export(&app, user).await.map(Body)
}
