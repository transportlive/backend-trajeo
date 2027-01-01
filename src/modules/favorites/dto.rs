//! Settings of a favourite.

use serde::{Deserialize, Serialize};

use super::model::{Favorite, FavoriteKind};
use crate::core::http::extract::parse_clock;
use crate::core::http::{ApiError, ApiResult};
use crate::modules::mail::model::Language;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notify {
    #[serde(default)]
    pub alerts: bool,
    pub delay_minutes: Option<u16>,
    #[serde(default = "every_day")]
    pub days: Vec<u8>,
    pub from: Option<String>,
    pub to: Option<String>,
}

fn every_day() -> Vec<u8> {
    (1..=7).collect()
}

impl Default for Notify {
    fn default() -> Self {
        Self { alerts: false, delay_minutes: None, days: every_day(), from: None, to: None }
    }
}

#[derive(Deserialize)]
pub struct FavoriteBody {
    notify: Option<Notify>,
}

impl FavoriteBody {
    pub fn check(self, user_id: String, kind: FavoriteKind, id: String) -> ApiResult<Favorite> {
        let notify = self.notify.unwrap_or_default();
        if notify.delay_minutes.is_some_and(|m| !(1..=120).contains(&m)) {
            return Err(ApiError::bad_request("delayMinutes must be between 1 and 120"));
        }
        if notify.days.iter().any(|d| !(1..=7).contains(d)) {
            return Err(ApiError::bad_request("days go from 1 (Monday) to 7"));
        }
        Ok(Favorite {
            user_id,
            kind,
            id,
            alerts: notify.alerts,
            delay_minutes: notify.delay_minutes,
            days: notify.days.iter().fold(0, |bits, d| bits | 1 << (d - 1)),
            from_minute: parse_clock(notify.from.as_deref())?,
            to_minute: parse_clock(notify.to.as_deref())?,
            created_at: 0,
            language: Language::default(),
        })
    }
}

pub fn parse_kind(kind: &str) -> ApiResult<FavoriteKind> {
    FavoriteKind::parse(kind).ok_or_else(|| ApiError::bad_request("kind must be route or stop"))
}
