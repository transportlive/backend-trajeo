//! Photos and notices as the app receives them.

use serde::Serialize;

use super::model::{Notice, Photo, PhotoStatus, SIZES};
use crate::core::time::local_month;

/// Public view: the month, never the time, and no link to a vehicle or a trip.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoView {
    id: String,
    route_id: String,
    vehicle_model: Option<String>,
    month: String,
    credit: String,
    url: String,
    thumb_url: String,
}

impl From<&Photo> for PhotoView {
    fn from(photo: &Photo) -> Self {
        let [url, thumb_url] = SIZES.map(|size| format!("/v1/photos/{}/{size}.webp", photo.id));
        Self {
            id: photo.id.clone(),
            route_id: photo.route_id.clone(),
            vehicle_model: photo.vehicle_model.clone(),
            month: local_month(photo.created_at),
            credit: photo.credit.clone(),
            url,
            thumb_url,
        }
    }
}

/// For the author: the decision too.
#[derive(Serialize)]
pub struct OwnPhotoView {
    #[serde(flatten)]
    photo: PhotoView,
    status: PhotoStatus,
    reason: Option<String>,
}

impl From<&Photo> for OwnPhotoView {
    fn from(photo: &Photo) -> Self {
        Self { photo: photo.into(), status: photo.status, reason: photo.reason.clone() }
    }
}

/// Contact details are left out: whoever holds the id is not always the author.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeView {
    notice_id: String,
    photo_id: String,
    status: &'static str,
    received_at: i64,
    decision: Option<String>,
    reason: Option<String>,
    decided_at: Option<i64>,
}

impl From<Notice> for NoticeView {
    fn from(notice: Notice) -> Self {
        Self {
            status: if notice.decided_at.is_some() { "decided" } else { "open" },
            notice_id: notice.id,
            photo_id: notice.photo_id,
            received_at: notice.received_at,
            decision: notice.decision,
            reason: notice.decision_reason,
            decided_at: notice.decided_at,
        }
    }
}
