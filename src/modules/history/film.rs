//! Frames of the past as one binary answer.

use std::sync::Arc;

use axum::http::header::CONTENT_TYPE;
use axum::response::Response;

use super::recorder::RangeQuery;
use crate::app::App;
use crate::core::http::extract::Client;
use crate::core::http::{ApiResult, large};

/// More than half an hour of the whole network at its busiest.
const LARGEST: usize = 4 << 20;

/// Takes its room before building the answer: what waits then costs nothing.
pub async fn send_frames(app: Arc<App>, client: Client, query: RangeQuery) -> ApiResult<Response> {
    let shared = app.clone();
    let work = move || shared.history.query(&shared.state().timetable, &query);
    let headers = [(CONTENT_TYPE, "application/octet-stream")];
    large::send(&app, &client, LARGEST, headers, work).await
}
