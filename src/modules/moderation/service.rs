//! What a moderator can see and decide.

use super::dto::{NoticeDecisionBody, PhotoDecisionBody};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::StoreError;
use crate::core::http::{ApiError, ApiResult};
use crate::modules::photos::images::hide_areas;
use crate::modules::photos::model::{Photo, PhotoFilter, PhotoStatus, QueuedNotice};
use crate::modules::photos::service::{delete_files, read_file};

pub async fn photos(app: &App, (offset, limit): (u32, u32)) -> ApiResult<Vec<Photo>> {
    let photos = app.store(move |s| {
        let filter = PhotoFilter { status: Some(PhotoStatus::Pending), ..Default::default() };
        s.photos(&filter, offset, limit)
    });
    Ok(photos.await?)
}

pub async fn image(app: &App, id: String, size: u32) -> ApiResult<Vec<u8>> {
    let photo = app.store(move |s| s.photo(&id)).await?;
    let photo = photo.ok_or_else(|| ApiError::not_found("no such image"))?;
    read_file(app, &photo.id, size).await
}

fn already_decided() -> ApiError {
    ApiError::quota("already decided")
}

pub async fn decide_photo(
    app: &App,
    moderator: String,
    id: String,
    body: PhotoDecisionBody,
) -> ApiResult<PhotoStatus> {
    let status = body.check()?;
    let wanted = id.clone();
    let photo = app.store(move |s| s.photo(&wanted)).await?;
    let photo = photo.ok_or_else(|| ApiError::not_found("no such photo"))?;
    if photo.status != PhotoStatus::Pending {
        return Err(already_decided());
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
                &moderator,
                real_now(),
            )?;
            Ok((decided, decided || s.photo(&photo.id)?.is_some()))
        })
        .await?;
    if !exists {
        // Deleted by its author while areas were being hidden, which wrote the
        // files again.
        delete_files(app, vec![id]).await.map_err(ApiError::internal)?;
        return Err(ApiError::not_found("no such photo"));
    }
    if decided { Ok(status) } else { Err(already_decided()) }
}

pub async fn notices(app: &App, (offset, limit): (u32, u32)) -> ApiResult<Vec<QueuedNotice>> {
    Ok(app.store(move |s| s.open_notices(offset, limit)).await?)
}

/// Returns the name of the decision.
pub async fn decide_notice(
    app: &App,
    moderator: String,
    id: String,
    body: NoticeDecisionBody,
) -> ApiResult<&'static str> {
    body.check()?;
    let remove = body.removes();
    let decision = if remove { "remove" } else { "keep" };
    let removed = app
        .store(move |s| {
            let Some(notice) = s.notice(&id)? else { return Ok(None) };
            let now = real_now();
            let whole = remove || body.whole_photo;
            if !s.decide_notice(&id, decision, &body.reason, &moderator, now, whole)? {
                return Err(StoreError::Conflict);
            }
            if remove {
                let (from, to) = (PhotoStatus::Approved, PhotoStatus::Removed);
                s.decide_photo(&notice.photo_id, from, to, &body.reason, &moderator, now)?;
            }
            Ok(Some(notice.photo_id))
        })
        .await?
        .ok_or_else(|| ApiError::not_found("no such notice"))?;
    if remove {
        delete_files(app, vec![removed]).await.map_err(ApiError::internal)?;
    }
    Ok(decision)
}
