//! Decisions by a person. The moderator must hide faces and number plates, or
//! reject the photo: nothing detects them automatically.

use std::sync::Arc;

use axum::Json as Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde::Deserialize;
use serde_json::{Value, json};

use super::error::{ApiError, ApiResult};
use super::extract::{Json, Moderator, Query, parse_cursor};
use super::photos::{Page, enabled, page, parse_size, send_file, view};
use crate::app::App;
use crate::clock::real_now;
use crate::photos::{Area, hide_areas};
use crate::store::{PhotoFilter, PhotoStatus};

pub async fn photos(
    State(app): State<Arc<App>>,
    _: Moderator,
    Query(params): Query<Page>,
) -> ApiResult<Body<Value>> {
    enabled(&app)?;
    let offset = parse_cursor(params.cursor.as_deref())?;
    let limit = params.limit.unwrap_or(30).clamp(1, 100);
    let photos = app
        .store(move |s| {
            let filter = PhotoFilter { status: Some(PhotoStatus::Pending), ..Default::default() };
            s.photos(&filter, offset, limit)
        })
        .await?;
    let items = photos
        .iter()
        .map(|p| {
            let mut item = view(p);
            // The public address does not serve pending photos.
            for key in ["url", "thumbUrl"] {
                let address =
                    item[key].as_str().unwrap_or_default().replace("/v1/", "/v1/moderation/");
                item[key] = json!(address);
            }
            item["createdAt"] = json!(p.created_at);
            item
        })
        .collect();
    Ok(Body(page(items, offset, limit)))
}

pub async fn image(
    State(app): State<Arc<App>>,
    _: Moderator,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<Response> {
    enabled(&app)?;
    let size = parse_size(&file)?;
    let photo = app.store(move |s| s.photo(&id)).await?;
    let photo = photo.ok_or_else(|| ApiError::not_found("no such image"))?;
    send_file(&app, &photo.id, size, "no-store").await
}

fn check_reason(reason: &str) -> ApiResult<()> {
    if reason.trim().is_empty() || reason.chars().count() > 1_000 {
        return Err(ApiError::bad_request("reason must have 1 to 1000 characters"));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum PhotoDecision {
    Approve,
    Reject,
}

#[derive(Deserialize)]
pub struct PhotoDecisionBody {
    decision: PhotoDecision,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    blur: Vec<Area>,
}

pub async fn decide_photo(
    State(app): State<Arc<App>>,
    Moderator(moderator): Moderator,
    Path(id): Path<String>,
    Json(body): Json<PhotoDecisionBody>,
) -> ApiResult<Body<Value>> {
    enabled(&app)?;
    if body.blur.len() > 50 || !body.blur.iter().all(Area::is_valid) {
        return Err(ApiError::bad_request("blur areas are fractions between 0 and 1"));
    }
    let status = match body.decision {
        PhotoDecision::Approve => PhotoStatus::Approved,
        PhotoDecision::Reject => PhotoStatus::Rejected,
    };
    if status == PhotoStatus::Rejected {
        // The author is always told why (DSA article 17).
        check_reason(&body.reason)?;
    }
    let wanted = id.clone();
    let photo = app.store(move |s| s.photo(&wanted)).await?;
    let photo = photo.ok_or_else(|| ApiError::not_found("no such photo"))?;
    if photo.status != PhotoStatus::Pending {
        return Err(ApiError::new(StatusCode::CONFLICT, "conflict", "already decided"));
    }
    if status == PhotoStatus::Approved && !body.blur.is_empty() {
        // Hidden before the status changes: the clear image is never public.
        let (dir, file_id, areas) = (app.photo_dir(), photo.id.clone(), body.blur);
        let hidden = app.image_slots.run(move || hide_areas(&dir, &file_id, &areas)).await?;
        hidden.map_err(ApiError::internal)?;
    }
    let (decided, exists) = app
        .store(move |s| {
            let decided = s.decide_photo(
                &photo.id,
                PhotoStatus::Pending,
                status,
                &body.reason,
                &moderator.id,
                real_now(),
            )?;
            Ok((decided, decided || s.photo(&photo.id)?.is_some()))
        })
        .await?;
    if !exists {
        // Deleted by its author while areas were being hidden, which wrote the
        // files again.
        let gone = vec![id];
        crate::jobs::delete_photo_files(&app, gone).await.map_err(ApiError::internal)?;
        return Err(ApiError::not_found("no such photo"));
    }
    if !decided {
        return Err(ApiError::new(StatusCode::CONFLICT, "conflict", "already decided"));
    }
    Ok(Body(json!({"id": id, "status": status})))
}

pub async fn notices(
    State(app): State<Arc<App>>,
    _: Moderator,
    Query(params): Query<Page>,
) -> ApiResult<Body<Value>> {
    let offset = parse_cursor(params.cursor.as_deref())?;
    let limit = params.limit.unwrap_or(30).clamp(1, 100);
    let notices = app.store(move |s| s.open_notices(offset, limit)).await?;
    let items: Vec<Value> = notices
        .iter()
        .map(|queued| {
            let n = &queued.notice;
            json!({
                "urgent": n.urgent, "openForPhoto": queued.about_photo,
                "noticeId": n.id, "photoId": n.photo_id, "reason": n.reason,
                "explanation": n.explanation, "contactName": n.contact_name,
                "contactEmail": n.contact_email, "receivedAt": n.received_at,
            })
        })
        .collect();
    Ok(Body(page(items, offset, limit)))
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum NoticeDecision {
    Remove,
    Keep,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeDecisionBody {
    decision: NoticeDecision,
    reason: String,
    /// Gives the same answer to every open notice about this photo. Always the
    /// case when the photo is removed.
    #[serde(default)]
    whole_photo: bool,
}

pub async fn decide_notice(
    State(app): State<Arc<App>>,
    Moderator(moderator): Moderator,
    Path(id): Path<String>,
    Json(body): Json<NoticeDecisionBody>,
) -> ApiResult<Body<Value>> {
    check_reason(&body.reason)?;
    let remove = matches!(body.decision, NoticeDecision::Remove);
    let decision = if remove { "remove" } else { "keep" };
    let notice_id = id.clone();
    let removed = app
        .store(move |s| {
            let Some(notice) = s.notice(&id)? else { return Ok(None) };
            let now = real_now();
            let whole = remove || body.whole_photo;
            if !s.decide_notice(&id, decision, &body.reason, &moderator.id, now, whole)? {
                return Err(crate::store::StoreError::Conflict);
            }
            if remove {
                let (from, to) = (PhotoStatus::Approved, PhotoStatus::Removed);
                s.decide_photo(&notice.photo_id, from, to, &body.reason, &moderator.id, now)?;
            }
            Ok(Some(notice.photo_id))
        })
        .await?
        .ok_or_else(|| ApiError::not_found("no such notice"))?;
    if remove {
        crate::jobs::delete_photo_files(&app, vec![removed]).await.map_err(ApiError::internal)?;
    }
    Ok(Body(json!({"noticeId": notice_id, "status": "decided", "decision": decision})))
}
