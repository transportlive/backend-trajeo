//! `/v1/reports/*` and `/v1/me/progress`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::State;
use axum::routing::{get, post};
use serde_json::Value;

use super::dto::{BodyReport, CrowdingBody};
use super::service::{self, Reporter};
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, DeviceId, Json};
use crate::modules::accounts::extract::{Auth, MaybeAuth};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/reports/crowding", post(crowding))
        .route("/v1/reports/body", post(body))
        .route("/v1/me/progress", get(progress))
}

async fn crowding(
    State(app): State<Arc<App>>,
    client: Client,
    MaybeAuth(user): MaybeAuth,
    device: DeviceId,
    Json(body): Json<CrowdingBody>,
) -> ApiResult<Body<Value>> {
    service::crowding(&app, Reporter { client, user, device }, body).await.map(Body)
}

async fn body(
    State(app): State<Arc<App>>,
    client: Client,
    MaybeAuth(user): MaybeAuth,
    device: DeviceId,
    Json(report): Json<BodyReport>,
) -> ApiResult<Body<Value>> {
    service::body(&app, &Reporter { client, user, device }, &report).map(Body)
}

async fn progress(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    service::progress(&app, user.id).await.map(Body)
}
