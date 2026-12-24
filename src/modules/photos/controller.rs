//! `/v1/photos`, `/v1/me/photos` and `/v1/notices`.

use std::sync::Arc;

use axum::Json as Body;
use axum::Router;
use axum::extract::multipart::MultipartError;
use axum::extract::{DefaultBodyLimit, Multipart, Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use serde_json::{Value, json};

use super::dto::{FlagBody, ListFilter, Upload};
use super::images::MAX_UPLOAD_BYTES;
use super::response::{NoticeView, OwnPhotoView, PhotoView};
use super::service;
use crate::app::App;
use crate::core::http::extract::{Client, Json, Page, Query};
use crate::core::http::{ApiError, ApiResult, Paged, webp};
use crate::modules::accounts::extract::Auth;

/// The image, plus the text fields and the multipart envelope.
const PHOTO_BODY_LIMIT: usize = MAX_UPLOAD_BYTES + 16 * 1024;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/photos", get(list))
        .route("/v1/me/photos", get(mine))
        .route("/v1/photos/{id}", delete(remove))
        .route("/v1/photos/{id}/{file}", get(image))
        .route("/v1/photos/{id}/flag", post(flag))
        .route("/v1/notices/{id}", get(notice))
}

/// Apart from the others: its body is larger.
pub fn uploads() -> Router<Arc<App>> {
    Router::new()
        .route("/v1/photos", put(method_hint).post(upload))
        .layer(DefaultBodyLimit::max(PHOTO_BODY_LIMIT))
}

async fn list(
    State(app): State<Arc<App>>,
    Query(filter): Query<ListFilter>,
) -> ApiResult<Body<Paged<PhotoView>>> {
    service::enabled(&app)?;
    let bounds = filter.page()?;
    let photos = service::list(&app, filter, bounds).await?;
    Ok(Body(Paged::new(photos.iter().map(PhotoView::from).collect(), bounds)))
}

async fn mine(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Query(params): Query<Page>,
) -> ApiResult<Body<Paged<OwnPhotoView>>> {
    service::enabled(&app)?;
    let bounds = params.check()?;
    let photos = service::mine(&app, user.id, bounds).await?;
    Ok(Body(Paged::new(photos.iter().map(OwnPhotoView::from).collect(), bounds)))
}

async fn method_hint() -> ApiError {
    ApiError::new(StatusCode::METHOD_NOT_ALLOWED, "bad_request", "method not allowed")
}

fn invalid(error: MultipartError) -> ApiError {
    match error.status() {
        StatusCode::PAYLOAD_TOO_LARGE => ApiError::too_large(),
        _ => ApiError::bad_request("invalid multipart body"),
    }
}

async fn read_form(mut form: Multipart) -> ApiResult<Upload> {
    let mut upload = Upload::default();
    while let Some(field) = form.next_field().await.map_err(invalid)? {
        let name = field.name().unwrap_or_default().to_owned();
        if name == "image" {
            let bytes = field.bytes().await.map_err(invalid)?;
            if bytes.len() > MAX_UPLOAD_BYTES {
                return Err(ApiError::too_large());
            }
            upload.image = Some(bytes);
        } else {
            upload.set(&name, field.text().await.map_err(invalid)?)?;
        }
    }
    Ok(upload)
}

async fn upload(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    client: Client,
    form: Multipart,
) -> ApiResult<(StatusCode, Body<Value>)> {
    let _place = service::admit(&app, &client, &user).await?;
    let id = service::add(&app, user, read_form(form).await?).await?;
    Ok((StatusCode::CREATED, Body(json!({"id": id, "status": "pending"}))))
}

async fn image(
    State(app): State<Arc<App>>,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<Response> {
    service::enabled(&app)?;
    let bytes = service::public_image(&app, id, &file).await?;
    // Short enough for a withdrawn photo to disappear quickly.
    Ok(webp(bytes, "public, max-age=3600"))
}

async fn remove(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    service::remove(&app, &user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn flag(
    State(app): State<Arc<App>>,
    client: Client,
    Path(id): Path<String>,
    Json(body): Json<FlagBody>,
) -> ApiResult<(StatusCode, Body<Value>)> {
    service::enabled(&app)?;
    let id = service::flag(&app, &client, id, body).await?;
    Ok((StatusCode::CREATED, Body(json!({"noticeId": id}))))
}

async fn notice(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<Body<NoticeView>> {
    Ok(Body(service::notice(&app, id).await?.into()))
}
