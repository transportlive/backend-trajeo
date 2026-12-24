//! What the handlers of all modules share.

pub mod cached;
pub mod error;
pub mod extract;
pub mod guard;
pub mod large;

use std::time::Duration;

use axum::http::HeaderName;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

pub use error::{ApiError, ApiResult};

pub const SERVICE_TIME: HeaderName = HeaderName::from_static("x-service-time");
pub const DEVICE_ID: HeaderName = HeaderName::from_static("x-device-id");

/// How long a request waits for its turn.
pub const PATIENCE: Duration = Duration::from_secs(5);

/// Part of a list, with where the next part starts.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Paged<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

impl<T> Paged<T> {
    pub fn new(items: Vec<T>, (offset, limit): (u32, u32)) -> Self {
        let full = items.len() as u32 == limit;
        Self { items, next_cursor: full.then(|| (offset + limit).to_string()) }
    }
}

/// An image of ours, with how long it may be kept.
pub fn webp(bytes: Vec<u8>, cache: &'static str) -> Response {
    ([(CONTENT_TYPE, "image/webp"), (CACHE_CONTROL, cache)], bytes).into_response()
}
