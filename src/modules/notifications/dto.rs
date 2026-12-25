//! A phone or a browser to register or to forget.

use serde::Deserialize;

use super::model::Device;
use super::push::is_expo_token;
use super::web::subscription::Subscription;
use crate::core::http::{ApiError, ApiResult};

pub const WEB: &str = "web";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceBody {
    push_token: Option<String>,
    #[serde(default)]
    platform: Option<String>,
    subscription: Option<SubscriptionBody>,
}

/// As a browser writes it.
#[derive(Deserialize)]
struct SubscriptionBody {
    endpoint: String,
    keys: Keys,
}

#[derive(Deserialize)]
struct Keys {
    p256dh: String,
    auth: String,
}

impl DeviceBody {
    fn token(&self) -> Option<String> {
        match &self.subscription {
            Some(SubscriptionBody { endpoint, keys }) => {
                Some(Subscription::new(endpoint, &keys.p256dh, &keys.auth)?.to_token())
            }
            None => self.push_token.clone(),
        }
    }

    /// What names the device, to forget it.
    pub fn named(&self) -> ApiResult<String> {
        self.token().ok_or_else(|| ApiError::bad_request("pushToken or subscription is missing"))
    }

    pub fn check(self) -> ApiResult<Device> {
        let platform = self.platform.as_deref().unwrap_or_default();
        if platform == WEB {
            let token = self.token().filter(|_| self.subscription.is_some());
            let refused = || ApiError::bad_request("subscription is not one of a known browser");
            return Ok(Device { push_token: token.ok_or_else(refused)?, platform: WEB.to_owned() });
        }
        let token = self.push_token.filter(|token| is_expo_token(token));
        let push_token =
            token.ok_or_else(|| ApiError::bad_request("pushToken is not an Expo push token"))?;
        if platform != "ios" && platform != "android" {
            return Err(ApiError::bad_request("platform must be ios, android or web"));
        }
        Ok(Device { push_token, platform: platform.to_owned() })
    }
}
