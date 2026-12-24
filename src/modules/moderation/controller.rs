//! `/v1/moderation/*`, for moderators only.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use serde_json::{Value, json};

use super::dto::{NoticeDecisionBody, PhotoDecisionBody};
use super::response::{open_notice, waiting_photo};
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Json, Query};
use crate::modules::accounts::extract::Moderator;
use crate::modules::photos::response::{page, webp};
use crate::modules::photos::service::{Page, enabled, parse_size};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/moderation/photos", get(photos))
        .route("/v1/moderation/photos/{id}", post(decide_photo))
        .route("/v1/moderation/photos/{id}/{file}", get(image))
        .route("/v1/moderation/notices", get(notices))
        .route("/v1/moderation/notices/{id}", post(decide_notice))
}

async fn photos(
    State(app): State<Arc<App>>,
    _: Moderator,
    Query(params): Query<Page>,
) -> ApiResult<Body<Value>> {
    enabled(&app)?;
    let bounds = params.check()?;
    let photos = service::photos(&app, bounds).await?;
    Ok(Body(page(photos.iter().map(waiting_photo).collect(), bounds)))
}

async fn image(
    State(app): State<Arc<App>>,
    _: Moderator,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<Response> {
    enabled(&app)?;
    let bytes = service::image(&app, id, parse_size(&file)?).await?;
    Ok(webp(bytes, "no-store"))
}

async fn decide_photo(
    State(app): State<Arc<App>>,
    Moderator(moderator): Moderator,
    Path(id): Path<String>,
    Json(body): Json<PhotoDecisionBody>,
) -> ApiResult<Body<Value>> {
    enabled(&app)?;
    let status = service::decide_photo(&app, moderator.id, id.clone(), body).await?;
    Ok(Body(json!({"id": id, "status": status})))
}

async fn notices(
    State(app): State<Arc<App>>,
    _: Moderator,
    Query(params): Query<Page>,
) -> ApiResult<Body<Value>> {
    let bounds = params.check()?;
    let notices = service::notices(&app, bounds).await?;
    Ok(Body(page(notices.iter().map(open_notice).collect(), bounds)))
}

async fn decide_notice(
    State(app): State<Arc<App>>,
    Moderator(moderator): Moderator,
    Path(id): Path<String>,
    Json(body): Json<NoticeDecisionBody>,
) -> ApiResult<Body<Value>> {
    let decision = service::decide_notice(&app, moderator.id, id.clone(), body).await?;
    Ok(Body(json!({"noticeId": id, "status": "decided", "decision": decision})))
}
