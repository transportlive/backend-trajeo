//! What a person types to connect a television.

use serde::Deserialize;

use super::codes::read_code;
use crate::core::http::extract::clean_label;
use crate::core::http::{ApiError, ApiResult};
use crate::core::text::is_deceptive;

#[derive(Deserialize)]
pub struct CodeBody {
    code: String,
}

impl CodeBody {
    /// `None`: it cannot be a code. The answer is the one for a wrong code.
    pub fn read(&self) -> Option<String> {
        read_code(&self.code)
    }
}

#[derive(Deserialize)]
pub struct ConnectBody {
    code: String,
    name: String,
}

impl ConnectBody {
    pub fn check(&self) -> ApiResult<(Option<String>, String)> {
        if self.name.contains(is_deceptive) {
            return Err(ApiError::bad_request("name holds characters that show nothing"));
        }
        Ok((read_code(&self.code), clean_label(&self.name)?))
    }
}
