//! `/v1/admin/*`, for the admins only.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};

use super::dto::{ActBody, Confirmation, DaysQuery, KindBody, SearchBody};
use super::response::{AccountDetail, AccountView, EntryView, Statistics};
use super::service;
use crate::app::App;
use crate::core::http::extract::{Client, Json, Page, Query};
use crate::core::http::{ApiResult, Paged};
use crate::modules::accounts::extract::Admin;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/admin/accounts/search", post(search))
        .route("/v1/admin/accounts/{id}", get(read).delete(delete))
        .route("/v1/admin/accounts/{id}/kind", put(set_kind))
        .route("/v1/admin/accounts/{id}/suspension", put(suspend).delete(reactivate))
        .route("/v1/admin/log", get(log))
        .route("/v1/admin/statistics", get(statistics))
}

async fn search(
    State(app): State<Arc<App>>,
    _: Admin,
    Json(body): Json<SearchBody>,
) -> ApiResult<Body<Paged<AccountView>>> {
    let (search, bounds) = body.check()?;
    let found = service::search(&app, search, bounds).await?;
    Ok(Body(Paged::new(found.into_iter().map(AccountView::listed).collect(), bounds)))
}

async fn read(
    State(app): State<Arc<App>>,
    Admin(admin): Admin,
    Path(id): Path<String>,
) -> ApiResult<Body<AccountDetail>> {
    service::open(&app, admin, id).await.map(Body)
}

async fn set_kind(
    State(app): State<Arc<App>>,
    client: Client,
    Admin(admin): Admin,
    Path(id): Path<String>,
    Json(body): Json<KindBody>,
) -> ApiResult<Body<AccountDetail>> {
    service::set_kind(&app, &client, admin, id, body).await.map(Body)
}

async fn suspend(
    State(app): State<Arc<App>>,
    client: Client,
    Admin(admin): Admin,
    Path(id): Path<String>,
    Json(body): Json<ActBody>,
) -> ApiResult<Body<AccountDetail>> {
    service::suspend(&app, &client, admin, id, body).await.map(Body)
}

async fn reactivate(
    State(app): State<Arc<App>>,
    client: Client,
    Admin(admin): Admin,
    Path(id): Path<String>,
    Json(body): Json<Confirmation>,
) -> ApiResult<Body<AccountDetail>> {
    service::reactivate(&app, &client, admin, id, body.current_password).await.map(Body)
}

async fn delete(
    State(app): State<Arc<App>>,
    client: Client,
    Admin(admin): Admin,
    Path(id): Path<String>,
    Json(body): Json<ActBody>,
) -> ApiResult<StatusCode> {
    service::delete(&app, &client, admin, id, body).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn log(
    State(app): State<Arc<App>>,
    _: Admin,
    Query(page): Query<Page>,
) -> ApiResult<Body<Paged<EntryView>>> {
    let bounds = page.check()?;
    let found = service::log(&app, bounds).await?;
    Ok(Body(Paged::new(found.into_iter().map(Into::into).collect(), bounds)))
}

async fn statistics(
    State(app): State<Arc<App>>,
    _: Admin,
    Query(query): Query<DaysQuery>,
) -> ApiResult<Body<Statistics>> {
    service::statistics(&app, query.check()?).await.map(Body)
}
