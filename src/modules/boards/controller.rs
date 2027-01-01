//! `/v1/me/boards`, and `/v1/display` for the screens.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};

use super::dto::{BoardBody, PreviewBody};
use super::response::{BoardList, BoardView, NewLink, Preview, Shown};
use super::{service, televisions};
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::extract::{Client, Json};
use crate::modules::accounts::extract::{Auth, BoardOwner};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/me/boards", get(list).post(create))
        .route("/v1/me/boards/preview", post(preview))
        .route("/v1/me/boards/{id}", get(read).put(change).delete(delete))
        .route("/v1/me/boards/{id}/link", post(make_link).delete(revoke_link))
        .route("/v1/display", get(display))
        .merge(televisions::controller::routes())
}

/// For any kind: what a person has left can always be seen and deleted.
async fn list(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<BoardList>> {
    service::list(&app, user).await.map(Body)
}

async fn read(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<Body<BoardView>> {
    service::read(&app, user, id).await.map(Body)
}

async fn delete(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    service::delete(&app, user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn create(
    State(app): State<Arc<App>>,
    BoardOwner(user): BoardOwner,
    Json(body): Json<BoardBody>,
) -> ApiResult<(StatusCode, Body<BoardView>)> {
    let board = service::create(&app, user, body.check()?).await?;
    Ok((StatusCode::CREATED, Body(board)))
}

async fn change(
    State(app): State<Arc<App>>,
    BoardOwner(user): BoardOwner,
    Path(id): Path<String>,
    Json(body): Json<BoardBody>,
) -> ApiResult<Body<BoardView>> {
    service::change(&app, user, id, body.check()?).await.map(Body)
}

async fn preview(
    State(app): State<Arc<App>>,
    BoardOwner(user): BoardOwner,
    Json(body): Json<PreviewBody>,
) -> ApiResult<Body<Preview>> {
    Ok(Body(Preview { data: service::preview(&app, user, body.check()?).await? }))
}

async fn make_link(
    State(app): State<Arc<App>>,
    BoardOwner(user): BoardOwner,
    Path(id): Path<String>,
) -> ApiResult<(StatusCode, Body<NewLink>)> {
    Ok((StatusCode::CREATED, Body(service::make_link(&app, user, id).await?)))
}

async fn revoke_link(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    service::revoke_link(&app, user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A secret comes in a header: addresses are written in logs and histories.
pub(super) fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers.get(AUTHORIZATION).and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "))
}

/// For the screens with a link and for the televisions connected with a code.
async fn display(
    State(app): State<Arc<App>>,
    client: Client,
    headers: HeaderMap,
) -> ApiResult<Body<Shown>> {
    service::display(&app, &client, bearer(&headers)).await.map(Body)
}
