//! The queues of a moderator.

use serde::Serialize;

use crate::core::time::local_month;
use crate::modules::photos::model::{Photo, QueuedNotice, SIZES};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingPhoto {
    id: String,
    route_id: String,
    vehicle_model: Option<String>,
    month: String,
    credit: String,
    url: String,
    thumb_url: String,
    created_at: i64,
}

impl From<&Photo> for WaitingPhoto {
    fn from(photo: &Photo) -> Self {
        // The public address does not serve pending photos.
        let address = |size| format!("/v1/moderation/photos/{}/{size}.webp", photo.id);
        let [url, thumb_url] = SIZES.map(address);
        Self {
            id: photo.id.clone(),
            route_id: photo.route_id.clone(),
            vehicle_model: photo.vehicle_model.clone(),
            month: local_month(photo.created_at),
            credit: photo.credit.clone(),
            url,
            thumb_url,
            created_at: photo.created_at,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenNotice {
    urgent: bool,
    open_for_photo: u32,
    notice_id: String,
    photo_id: String,
    reason: String,
    explanation: String,
    contact_name: Option<String>,
    contact_email: Option<String>,
    received_at: i64,
}

impl From<QueuedNotice> for OpenNotice {
    fn from(queued: QueuedNotice) -> Self {
        let notice = queued.notice;
        Self {
            urgent: notice.urgent,
            open_for_photo: queued.about_photo,
            notice_id: notice.id,
            photo_id: notice.photo_id,
            reason: notice.reason,
            explanation: notice.explanation,
            contact_name: notice.contact_name,
            contact_email: notice.contact_email,
            received_at: notice.received_at,
        }
    }
}
