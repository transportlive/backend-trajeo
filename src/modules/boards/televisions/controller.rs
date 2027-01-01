//! `/v1/televisions` for the televisions, `/v1/me/.../televisions` for their owner.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, post};

use super::super::controller::bearer;
use super::dto::{CodeBody, ConnectBody};
use super::response::{Awaited, FoundView, Opened, TelevisionView};
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Json};
use crate::modules::accounts::extract::{Auth, BoardOwner};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/televisions", post(open).get(wait).delete(leave))
        .route("/v1/me/televisions/code", post(find))
        .route("/v1/me/boards/{id}/televisions", post(connect))
        .route("/v1/me/boards/{id}/televisions/{television}", delete(disconnect))
}

async fn open(
    State(app): State<Arc<App>>,
    client: Client,
) -> ApiResult<(StatusCode, Body<Opened>)> {
    Ok((StatusCode::CREATED, Body(service::open(&app, &client)?)))
}

/// The secrets come in a header, as for `/v1/display`.
async fn wait(State(app): State<Arc<App>>, headers: HeaderMap) -> ApiResult<Body<Awaited>> {
    service::wait(&app, bearer(&headers)).await.map(Body)
}

async fn leave(State(app): State<Arc<App>>, headers: HeaderMap) -> ApiResult<StatusCode> {
    service::leave(&app, bearer(&headers)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A `POST`: a code does not belong in an address.
async fn find(
    State(app): State<Arc<App>>,
    BoardOwner(user): BoardOwner,
    client: Client,
    Json(body): Json<CodeBody>,
) -> ApiResult<Body<FoundView>> {
    service::find(&app, &client, &user, body.read()).map(Body)
}

async fn connect(
    State(app): State<Arc<App>>,
    BoardOwner(user): BoardOwner,
    client: Client,
    Path(id): Path<String>,
    Json(body): Json<ConnectBody>,
) -> ApiResult<(StatusCode, Body<TelevisionView>)> {
    let television = service::connect(&app, &client, user, id, body.check()?).await?;
    Ok((StatusCode::CREATED, Body(television)))
}

async fn disconnect(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path((id, television)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    service::disconnect(&app, user, id, television).await?;
    Ok(StatusCode::NO_CONTENT)
}
