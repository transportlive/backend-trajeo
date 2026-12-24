//! `/v1/contributions`, public, and `/v1/moderation/contributions`, for
//! moderators only.

use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, FromRequest, Path, Request, State};
use axum::http::header::{CONTENT_TYPE, ORIGIN};
use axum::http::{HeaderName, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form as WebForm, Json as Body, Router};

use super::dto::{ChangeBody, Form, ListFilter, Refusal};
use super::model::Language;
use super::response::{Full, Received, SummaryList, not_sent, thanks};
use super::service;
use crate::app::App;
use crate::core::http::extract::{Client, Json, Query};
use crate::core::http::{ApiError, ApiResult, Paged};
use crate::modules::accounts::extract::Moderator;

/// The longest message, when each of its letters takes twelve bytes in a form.
const BODY: usize = 32 * 1024;

pub fn routes() -> Router<Arc<App>> {
    let one = get(read).patch(change).delete(delete);
    Router::new()
        .route("/v1/contributions", post(submit).layer(DefaultBodyLimit::max(BODY)))
        .route("/v1/moderation/contributions", get(list))
        .route("/v1/moderation/contributions/{id}", one)
}

fn header(request: &Request, name: HeaderName) -> Option<String> {
    Some(String::from_utf8_lossy(request.headers().get(name)?.as_bytes()).into_owned())
}

/// A page without a script sends a form and gets a page of its own site back. A
/// program sends JSON and gets JSON.
async fn submit(State(app): State<Arc<App>>, client: Client, request: Request) -> Response {
    let Some(site) = service::site(&app) else {
        return ApiError::disabled("the form").into_response();
    };
    let kind = header(&request, CONTENT_TYPE).unwrap_or_default().to_ascii_lowercase();
    let is_form = kind.starts_with("application/x-www-form-urlencoded");
    let sender = service::check_sender(&app, header(&request, ORIGIN).as_deref(), is_form);
    if !is_form {
        return match json(&app, &client, sender, request).await {
            Ok(()) => (StatusCode::CREATED, Body(Received { received: true })).into_response(),
            Err(refusal) => refusal.error.into_response(),
        };
    }
    let (language, outcome) = match WebForm::from_request(request, &()).await {
        Ok(WebForm(fields)) => {
            let form = Form::from_fields(fields);
            let language = form.language();
            let outcome = match sender {
                Ok(()) => service::receive(&app, &client, form).await,
                Err(refusal) => Err(refusal),
            };
            (language, outcome)
        }
        Err(_) => (Language::French, Err(Refusal::new("form", ApiError::too_large()))),
    };
    // Only the name of the field: an address is kept in histories and logs. The text
    // is still in the form, one step back.
    let page = match outcome {
        Ok(()) => format!("{site}{}", thanks(language)),
        Err(refusal) => format!("{site}{}#{}", not_sent(language), refusal.about),
    };
    Redirect::to(&page).into_response()
}

async fn json(
    app: &Arc<App>,
    client: &Client,
    sender: Result<(), Refusal>,
    request: Request,
) -> Result<(), Refusal> {
    sender?;
    let Json(form) = Json::<Form>::from_request(request, &())
        .await
        .map_err(|error| Refusal::new("form", error))?;
    service::receive(app, client, form).await
}

async fn list(
    State(app): State<Arc<App>>,
    _: Moderator,
    Query(filter): Query<ListFilter>,
) -> ApiResult<Body<SummaryList>> {
    let bounds = filter.page()?;
    let (found, waiting) = service::list(&app, filter.state, bounds).await?;
    let Paged { items, next_cursor } = Paged::new(found.iter().map(Into::into).collect(), bounds);
    Ok(Body(SummaryList { items, next_cursor, waiting }))
}

async fn read(
    State(app): State<Arc<App>>,
    _: Moderator,
    Path(id): Path<String>,
) -> ApiResult<Body<Full>> {
    Ok(Body(service::read(&app, id).await?.into()))
}

async fn change(
    State(app): State<Arc<App>>,
    Moderator(moderator): Moderator,
    Path(id): Path<String>,
    Json(body): Json<ChangeBody>,
) -> ApiResult<Body<Full>> {
    Ok(Body(service::change(&app, moderator.id, id, body).await?.into()))
}

async fn delete(
    State(app): State<Arc<App>>,
    Moderator(moderator): Moderator,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    service::delete(&app, moderator.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
