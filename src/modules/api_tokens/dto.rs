//! A token to create.

use serde::Deserialize;

use super::model::DURATIONS;
use crate::core::http::extract::clean_label;
use crate::core::http::{ApiError, ApiResult};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewToken {
    name: String,
    /// Life of the token.
    days: u32,
    pub current_password: Option<String>,
}

impl NewToken {
    /// Name and life in days.
    pub fn check(&self) -> ApiResult<(String, u32)> {
        if !DURATIONS.contains(&self.days) {
            return Err(ApiError::bad_request("days must be 30, 90 or 365"));
        }
        Ok((clean_label(&self.name)?, self.days))
    }
}
