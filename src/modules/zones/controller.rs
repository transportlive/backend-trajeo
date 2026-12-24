//! `/v1/history/zone`, `/v1/history/zone/frames` and `/v1/me/zones`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use serde_json::{Value, json};

use super::dto::{ZoneBody, ZoneRequest};
use super::response::{self, ZoneView};
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Json};
use crate::modules::accounts::extract::Auth;
use crate::modules::carriers::service::measured;
use crate::modules::history::film::send_frames;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/history/zone", post(statistics))
        .route("/v1/history/zone/frames", post(frames))
        .route("/v1/me/zones", get(list).post(add))
        .route("/v1/me/zones/{id}", patch(change).delete(delete))
}

async fn statistics(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<ZoneRequest>,
) -> ApiResult<Response> {
    let (area, report) = service::statistics(&app, &client, body).await?;
    let (demo, carriers) = (app.config.is_demo(), measured(&app));
    Ok(Body(response::statistics(area.view(), &report, demo, &carriers)).into_response())
}

async fn frames(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<ZoneRequest>,
) -> ApiResult<Response> {
    let query = service::film(&app, &client, &body)?;
    send_frames(app, client, query).await
}

async fn list(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    let list = service::list(&app, user.id).await?;
    Ok(Body(json!({"items": list.iter().map(ZoneView::from).collect::<Vec<_>>()})))
}

async fn add(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<ZoneBody>,
) -> ApiResult<(StatusCode, Body<ZoneView>)> {
    let zone = service::add(&app, user.id, body).await?;
    Ok((StatusCode::CREATED, Body(ZoneView::from(&zone))))
}

async fn change(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(body): Json<ZoneBody>,
) -> ApiResult<Body<ZoneView>> {
    Ok(Body(ZoneView::from(&service::change(&app, user.id, &id, body).await?)))
}

async fn delete(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    service::delete(&app, user.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
