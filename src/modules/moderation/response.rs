//! The queues of a moderator.

use serde_json::{Value, json};

use crate::modules::photos::model::{Photo, QueuedNotice};
use crate::modules::photos::response::view;

pub fn waiting_photo(photo: &Photo) -> Value {
    let mut item = view(photo);
    // The public address does not serve pending photos.
    for key in ["url", "thumbUrl"] {
        let address = item[key].as_str().unwrap_or_default().replace("/v1/", "/v1/moderation/");
        item[key] = json!(address);
    }
    item["createdAt"] = json!(photo.created_at);
    item
}

pub fn open_notice(queued: &QueuedNotice) -> Value {
    let n = &queued.notice;
    json!({
        "urgent": n.urgent, "openForPhoto": queued.about_photo,
        "noticeId": n.id, "photoId": n.photo_id, "reason": n.reason,
        "explanation": n.explanation, "contactName": n.contact_name,
        "contactEmail": n.contact_email, "receivedAt": n.received_at,
    })
}
