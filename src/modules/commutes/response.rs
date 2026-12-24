//! A commute as its owner sees it.

use serde_json::{Value, json};

use super::model::Commute;
use crate::core::http::extract::clock_text;

pub fn commute_view(commute: &Commute) -> Value {
    json!({
        "id": commute.id,
        "name": commute.name,
        "fromStopId": commute.from_stop,
        "toStopId": commute.to_stop,
        "routeIds": commute.routes,
        "days": (1..=7).filter(|d| commute.days >> (d - 1) & 1 == 1).collect::<Vec<u8>>(),
        "between": [clock_text(Some(commute.from_minute)), clock_text(Some(commute.to_minute))],
    })
}
