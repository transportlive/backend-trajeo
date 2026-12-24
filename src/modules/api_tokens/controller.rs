//! `/v1/me/api-tokens` and `/v1/developers`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json as Body, Router};

use super::dto::NewToken;
use super::response::{CreatedToken, Offer, TokenList};
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Json};
use crate::modules::accounts::extract::Auth;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/developers", get(offer))
        .route("/v1/me/api-tokens", get(list).post(create))
        .route("/v1/me/api-tokens/{id}", delete(revoke))
}

async fn offer(State(app): State<Arc<App>>) -> Body<Offer> {
    Body(service::offer(&app))
}

async fn list(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<TokenList>> {
    Ok(Body(service::list(&app, user).await?))
}

async fn create(
    State(app): State<Arc<App>>,
    client: Client,
    Auth(user): Auth,
    Json(body): Json<NewToken>,
) -> ApiResult<(StatusCode, Body<CreatedToken>)> {
    let wanted = body.check()?;
    let created = service::create(&app, &client, user, wanted, body.current_password).await?;
    Ok((StatusCode::CREATED, Body(created)))
}

async fn revoke(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    service::revoke(&app, user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
