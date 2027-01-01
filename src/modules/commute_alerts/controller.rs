//! `/v1/me/commute-alerts` and `/v1/me/commutes/{id}/alert`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};

use super::dto::RuleBody;
use super::response::{AlertView, Overview, RuleView};
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::Json;
use crate::modules::accounts::extract::Auth;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/me/commute-alerts", get(list))
        .route("/v1/me/commute-alerts/{id}", get(one).delete(dismiss))
        .route("/v1/me/commutes/{id}/alert", put(change).delete(delete))
}

async fn list(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Overview>> {
    let (rules, news) = service::list(&app, user.id).await?;
    Ok(Body(Overview {
        demo: app.config.is_demo(),
        rules: rules.into_iter().map(RuleView::from).collect(),
        items: news.into_iter().map(AlertView::from).collect(),
    }))
}

async fn one(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<Body<AlertView>> {
    Ok(Body(service::one(&app, user.id, id).await?.into()))
}

async fn dismiss(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    service::dismiss(&app, user.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn change(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(body): Json<RuleBody>,
) -> ApiResult<Body<RuleView>> {
    Ok(Body(service::put(&app, user.id, id, body).await?.into()))
}

async fn delete(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    service::delete(&app, user.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
