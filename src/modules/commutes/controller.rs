//! `/v1/me/commutes`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch};
use serde_json::{Value, json};

use super::dto::CommuteBody;
use super::response::CommuteView;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::Json;
use crate::modules::accounts::extract::Auth;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/me/commutes", get(list).post(add))
        .route("/v1/me/commutes/{id}", patch(change).delete(delete))
}

async fn list(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    let list = service::list(&app, user.id).await?;
    Ok(Body(json!({"items": list.iter().map(CommuteView::from).collect::<Vec<_>>()})))
}

async fn add(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<CommuteBody>,
) -> ApiResult<(StatusCode, Body<CommuteView>)> {
    let commute = service::add(&app, user.id, body).await?;
    Ok((StatusCode::CREATED, Body(CommuteView::from(&commute))))
}

async fn change(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(body): Json<CommuteBody>,
) -> ApiResult<Body<CommuteView>> {
    Ok(Body(CommuteView::from(&service::change(&app, user.id, &id, body).await?)))
}

async fn delete(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    service::delete(&app, user.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
