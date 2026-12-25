//! `/v1/auth/*` and `/v1/me`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post, put};

use super::dto::{Credentials, KindBody, RefreshBody, Registration, UserPatch};
use super::extract::Auth;
use super::response::{Session, UpdatedUser, UserView};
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
        .route("/v1/me", get(me).patch(update))
        .route("/v1/me/kind", put(choose_kind))
}

async fn register(
    State(app): State<Arc<App>>,
    client: Client,
    device: DeviceId,
    Json(body): Json<Registration>,
) -> ApiResult<(StatusCode, Body<Session>)> {
    let session = service::register(&app, &client, device, body).await?;
    Ok((StatusCode::CREATED, Body(session)))
}

async fn login(
    State(app): State<Arc<App>>,
    client: Client,
    device: DeviceId,
    Json(body): Json<Credentials>,
) -> ApiResult<Body<Session>> {
    service::login(&app, &client, device, body).await.map(Body)
}

async fn refresh(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<RefreshBody>,
) -> ApiResult<Body<Session>> {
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
    device: DeviceId,
    Json(body): Json<UserPatch>,
) -> ApiResult<Body<UpdatedUser>> {
    service::update(&app, &client, device, user, body).await.map(Body)
}

async fn choose_kind(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<KindBody>,
) -> ApiResult<Body<UserView>> {
    service::choose_kind(&app, user, body.kind).await.map(Body)
}
