//! Photos and notices as the app receives them.

use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use super::images::SIZES;
use super::model::{Notice, Photo};
use crate::core::time::local_month;

/// Public view: the month, never the time, and no link to a vehicle or a trip.
pub fn view(photo: &Photo) -> Value {
    json!({
        "id": photo.id,
        "routeId": photo.route_id,
        "vehicleModel": photo.vehicle_model,
        "month": local_month(photo.created_at),
        "credit": photo.credit,
        "url": format!("/v1/photos/{}/{}.webp", photo.id, SIZES[0]),
        "thumbUrl": format!("/v1/photos/{}/{}.webp", photo.id, SIZES[1]),
    })
}

/// For the author: the decision too.
pub fn own_view(photo: &Photo) -> Value {
    let mut item = view(photo);
    item["status"] = json!(photo.status);
    item["reason"] = json!(photo.reason);
    item
}

pub fn page(items: Vec<Value>, (offset, limit): (u32, u32)) -> Value {
    let full = items.len() as u32 == limit;
    json!({"items": items, "nextCursor": full.then(|| (offset + limit).to_string())})
}

/// Contact details are left out: whoever holds the id is not always the author.
pub fn notice_view(notice: &Notice) -> Value {
    json!({
        "noticeId": notice.id,
        "photoId": notice.photo_id,
        "status": if notice.decided_at.is_some() { "decided" } else { "open" },
        "receivedAt": notice.received_at,
        "decision": notice.decision,
        "reason": notice.decision_reason,
        "decidedAt": notice.decided_at,
    })
}

/// An image of ours, with how long it may be kept.
pub fn webp(bytes: Vec<u8>, cache: &'static str) -> Response {
    ([(CONTENT_TYPE, "image/webp"), (CACHE_CONTROL, cache)], bytes).into_response()
}
