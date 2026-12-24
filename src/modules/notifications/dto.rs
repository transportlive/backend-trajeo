//! A phone to register or to forget.

use serde::Deserialize;

use super::model::Device;
use super::push::is_expo_token;
use crate::core::http::{ApiError, ApiResult};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceBody {
    pub push_token: String,
    #[serde(default)]
    platform: Option<String>,
}

impl DeviceBody {
    pub fn check(self) -> ApiResult<Device> {
        if !is_expo_token(&self.push_token) {
            return Err(ApiError::bad_request("pushToken is not an Expo push token"));
        }
        let platform = self.platform.unwrap_or_default();
        if platform != "ios" && platform != "android" {
            return Err(ApiError::bad_request("platform must be ios or android"));
        }
        Ok(Device { push_token: self.push_token, platform })
    }
}
