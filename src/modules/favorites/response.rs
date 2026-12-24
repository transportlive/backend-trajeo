//! A favourite as its owner sees it.

use serde::Serialize;

use super::dto::Notify;
use super::model::Favorite;
use crate::core::http::extract::{clock_text, week_days};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteView {
    pub kind: &'static str,
    pub id: String,
    pub notify: Notify,
    pub created_at: i64,
}

impl From<&Favorite> for FavoriteView {
    fn from(favorite: &Favorite) -> Self {
        Self {
            kind: favorite.kind.as_str(),
            id: favorite.id.clone(),
            notify: Notify {
                alerts: favorite.alerts,
                delay_minutes: favorite.delay_minutes,
                days: week_days(favorite.days),
                from: clock_text(favorite.from_minute),
                to: clock_text(favorite.to_minute),
            },
            created_at: favorite.created_at,
        }
    }
}
