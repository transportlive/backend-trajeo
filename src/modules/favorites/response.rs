//! A favourite as its owner sees it.

use serde_json::{Value, json};

use super::dto::Notify;
use super::model::Favorite;
use crate::core::http::extract::clock_text;

pub fn favorite_view(favorite: &Favorite) -> Value {
    json!({
        "kind": favorite.kind.as_str(),
        "id": favorite.id,
        "notify": Notify {
            alerts: favorite.alerts,
            delay_minutes: favorite.delay_minutes,
            days: (1..=7).filter(|d| favorite.days >> (d - 1) & 1 == 1).collect(),
            from: clock_text(favorite.from_minute),
            to: clock_text(favorite.to_minute),
        },
        "createdAt": favorite.created_at,
    })
}
