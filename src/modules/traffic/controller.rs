//! `/v1/traffic`.

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use axum::routing::get;

use super::dto::Area;
use super::service;
use crate::app::App;
use crate::core::http::ApiResult;
use crate::core::http::cached::cached;
use crate::core::http::extract::Query;

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/v1/traffic", get(sections))
}

async fn sections(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    Query(area): Query<Area>,
) -> ApiResult<Response> {
    let (area, tolerance) = area.check()?;
    let published = service::published(&app)?;
    let [west, south, east, north] = area.0;
    // The states only change with their time, the lines with the timetable.
    let tag = format!(
        "{}-{}-{west}-{south}-{east}-{north}-{tolerance}",
        published.time, published.timetable.version
    );
    let demo = app.config.is_demo();
    let mut answer = cached(&headers, &tag, || service::view(&published, &area, tolerance, demo));
    let age = HeaderValue::from_static("public, max-age=20");
    answer.headers_mut().insert(header::CACHE_CONTROL, age);
    Ok(answer)
}
