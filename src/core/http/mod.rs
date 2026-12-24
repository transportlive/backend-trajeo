//! What the handlers of all modules share.

pub mod cached;
pub mod error;
pub mod extract;
pub mod guard;
pub mod large;

use std::time::Duration;

use axum::http::HeaderName;

pub use error::{ApiError, ApiResult};

pub const SERVICE_TIME: HeaderName = HeaderName::from_static("x-service-time");
pub const DEVICE_ID: HeaderName = HeaderName::from_static("x-device-id");

/// How long a request waits for its turn.
pub const PATIENCE: Duration = Duration::from_secs(5);
