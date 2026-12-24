//! `/v1/detours`.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use axum::routing::get;
use serde::Serialize;

use super::dto::{DetourQuery, LanguageQuery, language};
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::cached::cached;
use crate::core::http::extract::Query;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/detours", get(list)).route("/v1/detours/{id}", get(detail))
}

/// A detour opens and closes within minutes: kept less long than a timetable.
fn answer<T: Serialize>(headers: &HeaderMap, tag: u64, body: impl FnOnce() -> T) -> Response {
    let mut response = cached(headers, &format!("{tag:016x}"), body);
    let short = HeaderValue::from_static("public, max-age=20");
    response.headers_mut().insert(header::CACHE_CONTROL, short);
    response
}

async fn list(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Query(query): Query<DetourQuery>,
) -> ApiResult<Response> {
    let filter = query.check(&app.carriers)?;
    Ok(answer(&headers, service::tag(&app), || service::list(&app, &filter)))
}

async fn detail(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<LanguageQuery>,
) -> ApiResult<Response> {
    let tag = service::tag(&app);
    let detour = service::detail(&app, &id, language(query.lang.as_deref()))?;
    Ok(answer(&headers, tag, || detour))
}
