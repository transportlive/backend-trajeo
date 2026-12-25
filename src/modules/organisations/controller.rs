//! `/v1/me/administration-request`, and `/v1/admin/requests` for the admins.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};

use super::dto::{Decision, Form, ListFilter};
use super::response::{AskedList, OwnRequest};
use super::service;
use crate::app::App;
use crate::core::http::extract::{Json, Query};
use crate::core::http::{ApiResult, Paged};
use crate::modules::accounts::extract::{Admin, Auth};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/me/administration-request", get(own).put(ask).delete(withdraw))
        .route("/v1/admin/requests", get(list))
        .route("/v1/admin/requests/{id}", post(decide))
}

async fn own(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<OwnRequest>> {
    Ok(Body(OwnRequest { request: service::own(&app, user).await?.map(Into::into) }))
}

async fn ask(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<Form>,
) -> ApiResult<Body<OwnRequest>> {
    Ok(Body(OwnRequest { request: service::ask(&app, user, body).await?.map(Into::into) }))
}

async fn withdraw(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<StatusCode> {
    service::withdraw(&app, user).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list(
    State(app): State<Arc<App>>,
    _: Admin,
    Query(filter): Query<ListFilter>,
) -> ApiResult<Body<AskedList>> {
    let bounds = filter.page()?;
    let (found, waiting) = service::list(&app, filter.state, bounds).await?;
    let Paged { items, next_cursor } =
        Paged::new(found.into_iter().map(Into::into).collect(), bounds);
    Ok(Body(AskedList { items, next_cursor, waiting }))
}

async fn decide(
    State(app): State<Arc<App>>,
    Admin(admin): Admin,
    Path(id): Path<String>,
    Json(body): Json<Decision>,
) -> ApiResult<StatusCode> {
    service::decide(&app, admin, id, body).await?;
    Ok(StatusCode::NO_CONTENT)
}
