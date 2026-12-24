//! Life of a photo, from the upload to its deletion.

use tokio::sync::SemaphorePermit;

use super::dto::{FlagBody, ListFilter, Upload};
pub use super::dto::{Page, parse_size};
use super::images;
use super::model::{MAX_PENDING_PHOTOS, Notice, Photo, PhotoFilter, PhotoStatus};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::{self, Database};
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::Rule;
use crate::core::random::random_id;
use crate::modules::accounts::model::User;

pub fn enabled(app: &App) -> ApiResult<()> {
    if app.config.photos_enabled { Ok(()) } else { Err(ApiError::disabled("photos")) }
}

/// Every photo of a user, whatever its status. Blocking.
pub fn all_of(store: &Database, user_id: &str) -> database::Result<Vec<Photo>> {
    store.photos(&PhotoFilter { user_id: Some(user_id), ..Default::default() }, 0, 10_000)
}

/// Photos appear at least a day after they were sent, so that they do not
/// reveal where their author is.
fn visible_before(app: &App) -> i64 {
    real_now() - app.config.photo_delay_hours * 3_600
}

pub async fn list(app: &App, filter: ListFilter, page: (u32, u32)) -> ApiResult<Vec<Photo>> {
    let before = visible_before(app);
    let photos = app.store(move |s| {
        let filter = PhotoFilter {
            status: Some(PhotoStatus::Approved),
            route_id: filter.route_id.as_deref(),
            vehicle_model: filter.vehicle_model.as_deref(),
            created_before: Some(before),
            ..Default::default()
        };
        s.photos(&filter, page.0, page.1)
    });
    Ok(photos.await?)
}

pub async fn mine(app: &App, user_id: String, page: (u32, u32)) -> ApiResult<Vec<Photo>> {
    let photos = app.store(move |s| {
        let filter = PhotoFilter { user_id: Some(&user_id), ..Default::default() };
        s.photos(&filter, page.0, page.1)
    });
    Ok(photos.await?)
}

fn too_many_pending() -> ApiError {
    ApiError::conflict("too_many_pending", "wait until your other photos have been reviewed")
}

/// Before anything of the body is read. The permit is held until the photo is
/// stored: bodies wait in memory for their turn.
pub async fn admit<'a>(
    app: &'a App,
    client: &Client,
    user: &User,
) -> ApiResult<SemaphorePermit<'a>> {
    enabled(app)?;
    client.check(app, Rule::PhotoNetwork)?;
    app.limiter.check(Rule::Photo, &user.id).map_err(ApiError::rate_limited)?;
    let author = user.id.clone();
    if app.store(move |s| s.pending_photos(&author)).await? >= MAX_PENDING_PHOTOS {
        return Err(too_many_pending());
    }
    let free = rustix::fs::statvfs(&app.config.data_dir).map_err(ApiError::internal)?;
    if free.f_bavail * free.f_frsize < app.config.min_free_disk_mb * 1_048_576 {
        tracing::error!("photo refused: the data disk is almost full");
        return Err(ApiError::unavailable("no room for photos at the moment"));
    }
    app.uploads.try_acquire().map_err(|_| ApiError::unavailable("too many photos are being sent"))
}

/// Returns the id of the new photo.
pub async fn add(app: &App, user: User, form: Upload) -> ApiResult<String> {
    let image = form.image.ok_or_else(|| ApiError::bad_request("image is missing"))?;
    let route_id = form
        .route_id
        .filter(|id| app.state().timetable.find_route(id).is_some())
        .ok_or_else(|| ApiError::bad_request("routeId is missing or unknown"))?;
    let license = form.license.filter(|v| *v == app.config.photo_license_version);
    let license = license.ok_or_else(|| {
        ApiError::invalid("terms_required", "the current photo licence must be accepted")
    })?;

    let id = random_id();
    let (dir, file_id) = (app.photo_dir(), id.clone());
    let saved = app.image_slots.run(move || images::save_upload(&image, &dir, &file_id)).await?;
    saved.map_err(|_| {
        ApiError::unsupported(
            "expected a JPEG, PNG or WebP image of 320 px at least and 16 megapixels at most",
        )
    })?;
    let now = real_now();
    let photo = Photo {
        id: id.clone(),
        user_id: user.id,
        credit: user.display_name,
        route_id,
        vehicle_model: form.model,
        status: PhotoStatus::Pending,
        reason: None,
        license_version: license,
        license_accepted_at: now,
        open_data: form.open_data,
        created_at: now,
    };
    let added = app.store(move |s| s.add_photo(&photo)).await;
    if !matches!(added, Ok(true)) {
        images::delete_files(&app.photo_dir(), &id);
        added?;
        return Err(too_many_pending());
    }
    Ok(id)
}

pub async fn read_file(app: &App, id: &str, size: u32) -> ApiResult<Vec<u8>> {
    tokio::fs::read(images::path(&app.photo_dir(), id, size))
        .await
        .map_err(|_| ApiError::not_found("no such image"))
}

pub async fn public_image(app: &App, id: String, size: u32) -> ApiResult<Vec<u8>> {
    let photo = app.store(move |s| s.photo(&id)).await?;
    let photo = photo
        .filter(|p| p.status == PhotoStatus::Approved && p.created_at <= visible_before(app))
        .ok_or_else(|| ApiError::not_found("no such image"))?;
    read_file(app, &photo.id, size).await
}

pub async fn remove(app: &App, user: &User, id: String) -> ApiResult<()> {
    let wanted = id.clone();
    let photo = app.store(move |s| s.photo(&wanted)).await?;
    // Same answer for a photo of someone else and for an unknown one.
    let photo = photo
        .filter(|p| p.user_id == user.id)
        .ok_or_else(|| ApiError::not_found("not one of your photos"))?;
    // The row first: files without a row are cleaned up later, never the reverse.
    app.store(move |s| s.delete_photo(&id)).await?;
    delete_files(app, vec![photo.id]).await.map_err(ApiError::internal)
}

pub async fn delete_files(app: &App, ids: Vec<String>) -> anyhow::Result<()> {
    let dir = app.photo_dir();
    tokio::task::spawn_blocking(move || {
        for id in ids {
            images::delete_files(&dir, &id);
        }
    })
    .await?;
    Ok(())
}

/// Returns the id of the new notice.
pub async fn flag(app: &App, client: &Client, id: String, body: FlagBody) -> ApiResult<String> {
    client.check(app, Rule::Notice)?;
    body.check()?;
    let notice = Notice {
        id: random_id(),
        photo_id: id.clone(),
        urgent: body.is_urgent(),
        network: Some(app.tokens.pseudonym(&["notice", &client.site]).to_vec()),
        reason: body.reason,
        explanation: body.explanation,
        contact_name: body.contact_name,
        contact_email: body.contact_email,
        received_at: real_now(),
        decision: None,
        decision_reason: None,
        decided_at: None,
    };
    let notice_id = notice.id.clone();
    let added = app
        .store(move |s| {
            let known = s.photo(&id)?.is_some_and(|p| p.status == PhotoStatus::Approved);
            if !known {
                return Ok(None);
            }
            s.add_notice(&notice).map(Some)
        })
        .await?;
    if !added.ok_or_else(|| ApiError::not_found("no such photo"))? {
        // Their first reports are in the queue and will be read.
        return Err(ApiError::rate_limited(86_400));
    }
    Ok(notice_id)
}

pub async fn notice(app: &App, id: String) -> ApiResult<Notice> {
    let notice = app.store(move |s| s.notice(&id)).await?;
    notice.ok_or_else(|| ApiError::not_found("no such notice"))
}
