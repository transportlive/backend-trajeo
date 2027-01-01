//! `/v1/routes`, `/v1/shapes`, `/v1/stops` and `/v1/search`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use super::dto::{Choice, Language, SearchQuery, ShapeFilter, StopFilter};
use super::response::{SearchResult, ShapeList, StopList};
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::cached::cached_packed;
use crate::core::http::extract::{Client, Query};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/routes", get(all_routes))
        .route("/v1/routes/{id}", get(route))
        .route("/v1/shapes", get(shapes))
        .route("/v1/names", get(names))
        .route("/v1/stops", get(stops))
        .route("/v1/stops/{id}", get(stop))
        .route("/v1/search", get(search))
}

async fn all_routes(
    State(app): State<Arc<App>>,
    Query(choice): Query<Choice>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let wanted = choice.check(&app.carriers)?;
    let state = app.state();
    // The number changes with the shape of the answer.
    let tag = format!("{}-3", state.timetable.version);
    let (form, shared) = (wanted.key(), app.clone());
    let list = move || {
        let list = service::routes(&state.timetable, &shared.carriers, &wanted);
        serde_json::to_vec(&list).unwrap_or_default()
    };
    cached_packed(&headers, (&tag, &form), (&app.routes_answer, &app.list_slots), list).await
}

/// The names that are not the same in a language.
async fn names(
    State(app): State<Arc<App>>,
    Query(language): Query<Language>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let language = language.known();
    let timetable = app.state().timetable.clone();
    let tag = format!("{}-names-{language}", timetable.version);
    let list =
        move || serde_json::to_vec(&service::names(&timetable, language)).unwrap_or_default();
    cached_packed(&headers, (&tag, "names"), (&app.routes_answer, &app.list_slots), list).await
}

async fn route(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(language): Query<Language>,
) -> ApiResult<Json<impl Serialize>> {
    service::route(&app, &id, language.get()).map(Json)
}

async fn shapes(
    State(app): State<Arc<App>>,
    Query(filter): Query<ShapeFilter>,
) -> ApiResult<Json<ShapeList>> {
    Ok(Json(service::shapes(&app.state().timetable, filter.check()?)))
}

async fn stops(
    State(app): State<Arc<App>>,
    Query(filter): Query<StopFilter>,
) -> ApiResult<Json<StopList>> {
    Ok(Json(service::stops(&app, &filter.check(&app.carriers)?)))
}

async fn stop(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(language): Query<Language>,
) -> ApiResult<Json<impl Serialize>> {
    service::stop(&app, &id, language.get()).map(Json)
}

async fn search(
    State(app): State<Arc<App>>,
    client: Client,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<SearchResult>> {
    let (text, wanted) = query.check(&app.carriers)?;
    service::search(&app, &client, text, wanted).await.map(Json)
}
