use std::sync::Arc;

use axum::Json as Body;
use axum::extract::{Multipart, Path, State};
use axum::http::StatusCode;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use super::error::{ApiError, ApiResult};
use super::extract::{Auth, Client, Json, Query, parse_cursor};
use crate::app::App;
use crate::clock::real_now;
use crate::photos::{MAX_UPLOAD_BYTES, SIZES, path, save_upload};
use crate::random::random_id;
use crate::ratelimit::Rule;
use crate::store::{MAX_PENDING_PHOTOS, Notice, Photo, PhotoFilter, PhotoStatus};
use crate::time::local_month;

pub fn enabled(app: &App) -> ApiResult<()> {
    if app.config.photos_enabled { Ok(()) } else { Err(ApiError::disabled("photos")) }
}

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

/// Photos appear at least a day after they were sent, so that they do not
/// reveal where their author is.
fn visible_before(app: &App) -> i64 {
    real_now() - app.config.photo_delay_hours * 3_600
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListFilter {
    route_id: Option<String>,
    vehicle_model: Option<String>,
    cursor: Option<String>,
    limit: Option<u32>,
}

pub fn page(items: Vec<Value>, offset: u32, limit: u32) -> Value {
    let full = items.len() as u32 == limit;
    json!({"items": items, "nextCursor": full.then(|| (offset + limit).to_string())})
}

pub async fn list(
    State(app): State<Arc<App>>,
    Query(filter): Query<ListFilter>,
) -> ApiResult<Body<Value>> {
    enabled(&app)?;
    let offset = parse_cursor(filter.cursor.as_deref())?;
    let limit = filter.limit.unwrap_or(30).clamp(1, 100);
    let before = visible_before(&app);
    let photos = app
        .store(move |s| {
            let filter = PhotoFilter {
                status: Some(PhotoStatus::Approved),
                route_id: filter.route_id.as_deref(),
                vehicle_model: filter.vehicle_model.as_deref(),
                created_before: Some(before),
                ..Default::default()
            };
            s.photos(&filter, offset, limit)
        })
        .await?;
    Ok(Body(page(photos.iter().map(view).collect(), offset, limit)))
}

#[derive(Deserialize)]
pub struct Page {
    pub cursor: Option<String>,
    pub limit: Option<u32>,
}

pub async fn mine(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Query(params): Query<Page>,
) -> ApiResult<Body<Value>> {
    enabled(&app)?;
    let offset = parse_cursor(params.cursor.as_deref())?;
    let limit = params.limit.unwrap_or(30).clamp(1, 100);
    let photos = app
        .store(move |s| {
            s.photos(&PhotoFilter { user_id: Some(&user.id), ..Default::default() }, offset, limit)
        })
        .await?;
    let items = photos
        .iter()
        .map(|p| {
            let mut item = view(p);
            item["status"] = json!(p.status);
            item["reason"] = json!(p.reason);
            item
        })
        .collect();
    Ok(Body(page(items, offset, limit)))
}

pub async fn method_hint() -> ApiError {
    ApiError::new(StatusCode::METHOD_NOT_ALLOWED, "bad_request", "method not allowed")
}

fn clean_model(text: &str) -> ApiResult<Option<String>> {
    let model = text.trim();
    let valid = model.chars().count() <= 60
        && model.chars().all(|c| c.is_alphanumeric() || " .-/+'()".contains(c));
    match (model.is_empty(), valid) {
        (true, _) => Ok(None),
        (false, true) => Ok(Some(model.to_owned())),
        _ => Err(ApiError::bad_request("vehicleModel has unexpected characters")),
    }
}

fn too_many_pending() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "too_many_pending",
        "wait until your other photos have been reviewed",
    )
}

pub async fn upload(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    client: Client,
    mut form: Multipart,
) -> ApiResult<(StatusCode, Body<Value>)> {
    enabled(&app)?;
    client.check(&app, Rule::PhotoNetwork)?;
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
    // Held until the photo is stored: bodies wait in memory for their turn.
    let _upload = app
        .uploads
        .try_acquire()
        .map_err(|_| ApiError::unavailable("too many photos are being sent"))?;

    let (mut image, mut route_id, mut model) = (None, None, None);
    let (mut license, mut open_data) = (None, false);
    let invalid = |e: axum::extract::multipart::MultipartError| match e.status() {
        StatusCode::PAYLOAD_TOO_LARGE => ApiError::too_large(),
        _ => ApiError::bad_request("invalid multipart body"),
    };
    while let Some(field) = form.next_field().await.map_err(invalid)? {
        let name = field.name().unwrap_or_default().to_owned();
        if name == "image" {
            let bytes = field.bytes().await.map_err(invalid)?;
            if bytes.len() > MAX_UPLOAD_BYTES {
                return Err(ApiError::too_large());
            }
            image = Some(bytes);
            continue;
        }
        let value = field.text().await.map_err(invalid)?;
        match name.as_str() {
            "routeId" => route_id = Some(value),
            "vehicleModel" => model = clean_model(&value)?,
            "licenseVersion" => license = Some(value),
            "openDataConsent" => open_data = value == "true",
            _ => {}
        }
    }
    let image = image.ok_or_else(|| ApiError::bad_request("image is missing"))?;
    let route_id = route_id
        .filter(|id| app.state().timetable.find_route(id).is_some())
        .ok_or_else(|| ApiError::bad_request("routeId is missing or unknown"))?;
    let license = license.filter(|v| *v == app.config.photo_license_version).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "terms_required",
            "the current photo licence must be accepted",
        )
    })?;

    let id = random_id();
    let (dir, file_id) = (app.photo_dir(), id.clone());
    let saved = app.image_slots.run(move || save_upload(&image, &dir, &file_id)).await?;
    saved.map_err(|_| {
        ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media",
            "expected a JPEG, PNG or WebP image of 320 px at least and 16 megapixels at most",
        )
    })?;
    let now = real_now();
    let photo = Photo {
        id: id.clone(),
        user_id: user.id,
        credit: user.display_name,
        route_id,
        vehicle_model: model,
        status: PhotoStatus::Pending,
        reason: None,
        license_version: license,
        license_accepted_at: now,
        open_data,
        created_at: now,
    };
    let added = app.store(move |s| s.add_photo(&photo)).await;
    if !matches!(added, Ok(true)) {
        crate::photos::delete_files(&app.photo_dir(), &id);
        added?;
        return Err(too_many_pending());
    }
    Ok((StatusCode::CREATED, Body(json!({"id": id, "status": "pending"}))))
}

/// `1280.webp` or `320.webp`.
pub fn parse_size(file: &str) -> ApiResult<u32> {
    let size = file.strip_suffix(".webp").and_then(|s| s.parse().ok());
    size.filter(|s| SIZES.contains(s)).ok_or_else(|| ApiError::not_found("no such image"))
}

pub async fn send_file(app: &App, id: &str, size: u32, cache: &'static str) -> ApiResult<Response> {
    let bytes = tokio::fs::read(path(&app.photo_dir(), id, size))
        .await
        .map_err(|_| ApiError::not_found("no such image"))?;
    Ok(([(CONTENT_TYPE, "image/webp"), (CACHE_CONTROL, cache)], bytes).into_response())
}

pub async fn image(
    State(app): State<Arc<App>>,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<Response> {
    enabled(&app)?;
    let size = parse_size(&file)?;
    let photo = app.store(move |s| s.photo(&id)).await?;
    let photo = photo
        .filter(|p| p.status == PhotoStatus::Approved && p.created_at <= visible_before(&app))
        .ok_or_else(|| ApiError::not_found("no such image"))?;
    // Short enough for a withdrawn photo to disappear quickly.
    send_file(&app, &photo.id, size, "public, max-age=3600").await
}

pub async fn remove(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let photo = {
        let id = id.clone();
        app.store(move |s| s.photo(&id)).await?
    };
    // Same answer for a photo of someone else and for an unknown one.
    let photo = photo
        .filter(|p| p.user_id == user.id)
        .ok_or_else(|| ApiError::not_found("not one of your photos"))?;
    // The row first: files without a row are cleaned up later, never the reverse.
    app.store(move |s| s.delete_photo(&id)).await?;
    crate::jobs::delete_photo_files(&app, vec![photo.id]).await.map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlagBody {
    reason: String,
    explanation: String,
    contact_name: Option<String>,
    contact_email: Option<String>,
    good_faith: bool,
}

/// Reasons of the app that mean "a person can be recognised".
const URGENT: [&str; 3] = ["me", "person", "plate"];

pub async fn flag(
    State(app): State<Arc<App>>,
    client: Client,
    Path(id): Path<String>,
    Json(body): Json<FlagBody>,
) -> ApiResult<(StatusCode, Body<Value>)> {
    enabled(&app)?;
    client.check(&app, Rule::Notice)?;
    let short = |text: &Option<String>| text.as_ref().is_none_or(|t| t.chars().count() <= 254);
    if body.reason.trim().is_empty() || body.reason.chars().count() > 100 {
        return Err(ApiError::bad_request("reason must have 1 to 100 characters"));
    }
    if body.explanation.trim().is_empty() || body.explanation.chars().count() > 2_000 {
        return Err(ApiError::bad_request("explanation must have 1 to 2000 characters"));
    }
    if !short(&body.contact_name) || !short(&body.contact_email) {
        return Err(ApiError::bad_request("contact details are too long"));
    }
    if !body.good_faith {
        return Err(ApiError::bad_request("goodFaith must be confirmed"));
    }
    let notice = Notice {
        id: random_id(),
        photo_id: id.clone(),
        urgent: URGENT.contains(&body.reason.trim()),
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
    Ok((StatusCode::CREATED, Body(json!({"noticeId": notice_id}))))
}

/// Contact details are left out: whoever holds the id is not always the author.
pub async fn notice(State(app): State<Arc<App>>, Path(id): Path<String>) -> ApiResult<Body<Value>> {
    let notice = app
        .store(move |s| s.notice(&id))
        .await?
        .ok_or_else(|| ApiError::not_found("no such notice"))?;
    Ok(Body(json!({
        "noticeId": notice.id,
        "photoId": notice.photo_id,
        "status": if notice.decided_at.is_some() { "decided" } else { "open" },
        "receivedAt": notice.received_at,
        "decision": notice.decision,
        "reason": notice.decision_reason,
        "decidedAt": notice.decided_at,
    })))
}
