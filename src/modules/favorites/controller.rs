//! `/v1/me/favorites`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use serde_json::{Value, json};

use super::dto::{FavoriteBody, parse_kind};
use super::response::FavoriteView;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::Json;
use crate::modules::accounts::extract::Auth;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/me/favorites", get(list))
        .route("/v1/me/favorites/{kind}/{id}", get(one).put(put).delete(delete))
}

async fn list(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    let list = service::list(&app, user.id).await?;
    Ok(Body(json!({"items": list.iter().map(FavoriteView::from).collect::<Vec<_>>()})))
}

async fn one(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path((kind, id)): Path<(String, String)>,
) -> ApiResult<Body<FavoriteView>> {
    let favorite = service::get(&app, user.id, parse_kind(&kind)?, &id).await?;
    Ok(Body(FavoriteView::from(&favorite)))
}

async fn put(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path((kind, id)): Path<(String, String)>,
    Json(body): Json<FavoriteBody>,
) -> ApiResult<Body<FavoriteView>> {
    let favorite = service::put(&app, user.id, parse_kind(&kind)?, id, body).await?;
    Ok(Body(FavoriteView::from(&favorite)))
}

async fn delete(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path((kind, id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    service::delete(&app, user.id, parse_kind(&kind)?, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
