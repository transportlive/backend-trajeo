//! `/v1/auth/password/*` and `/v1/me/email/*`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;

use super::dto::{Forgotten, LinkBody, NewPassword, OpenBody};
use super::response::LinkView;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, DeviceId, Json};
use crate::modules::accounts::extract::Auth;
use crate::modules::accounts::response::{Session, UserView};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/auth/password/forgotten", post(forgotten))
        .route("/v1/auth/password/link", post(look))
        .route("/v1/auth/password/reset", post(reset))
        .route("/v1/auth/password/take-back", post(take_back))
        .route("/v1/me/email/send", post(send_proof))
        .route("/v1/me/email/verify", post(verify))
}

/// 202 whether an account has this address or not.
async fn forgotten(
    State(app): State<Arc<App>>,
    client: Client,
    device: DeviceId,
    Json(body): Json<Forgotten>,
) -> ApiResult<StatusCode> {
    service::forgotten(&app, &client, device, body).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn look(
    State(app): State<Arc<App>>,
    client: Client,
    device: DeviceId,
    Json(body): Json<OpenBody>,
) -> ApiResult<Body<LinkView>> {
    Ok(Body(LinkView::new(service::look(&app, &client, device, body).await?)))
}

async fn reset(
    State(app): State<Arc<App>>,
    client: Client,
    device: DeviceId,
    Json(body): Json<NewPassword>,
) -> ApiResult<Body<Session>> {
    service::reset(&app, &client, device, body).await.map(Body)
}

async fn take_back(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<LinkBody>,
) -> ApiResult<StatusCode> {
    service::take_back(&app, &client, body).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn send_proof(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    client: Client,
) -> ApiResult<StatusCode> {
    service::send_proof(&app, &client, user).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn verify(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    client: Client,
    Json(body): Json<LinkBody>,
) -> ApiResult<Body<UserView>> {
    service::verify(&app, &client, user, body).await.map(Body)
}
