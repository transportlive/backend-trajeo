//! `/v1/me/dashboard` and its figures.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::State;
use axum::routing::get;
use serde_json::{Value, json};

use super::dto::{DashboardBody, Params};
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Json, Query};
use crate::modules::accounts::extract::Auth;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/me/dashboard", get(show).put(save))
        .route("/v1/me/dashboard/data", get(data))
}

async fn show(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    Ok(Body(json!({"widgets": service::get(&app, user.id).await?})))
}

async fn save(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<DashboardBody>,
) -> ApiResult<Body<Value>> {
    let widgets = body.check()?;
    service::put(&app, user.id, &widgets).await?;
    Ok(Body(json!({"widgets": widgets})))
}

async fn data(
    State(app): State<Arc<App>>,
    client: Client,
    Auth(user): Auth,
    Query(params): Query<Params>,
) -> ApiResult<Body<Value>> {
    service::data(&app, &client, user.id, params.days()?).await.map(Body)
}
