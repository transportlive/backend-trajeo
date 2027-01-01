//! `/pages/*`: what the web server of the site shows on its own origin.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use super::dto::Address;
use super::model::{Answer, Language};
use super::{preview, response, robots, service};
use crate::app::App;
use crate::core::http::{ApiError, ApiResult};

const HTML: &str = "text/html; charset=utf-8";
const TEXT: &str = "text/plain; charset=utf-8";
const XML: &str = "application/xml; charset=utf-8";

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/robots.txt", get(async || robots::API_ROBOTS))
        .route("/pages/robots.txt", get(robots_file))
        .route("/pages/llms.txt", get(llms_file))
        .route("/pages/sitemap.xml", get(sitemap_index))
        .route("/pages/sitemaps/{part}", get(sitemap_part))
        .route("/pages/preview/stop/{id}", get(stop_preview))
        .route("/pages/{*path}", get(page))
}

async fn page(
    State(app): State<Arc<App>>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    let site = &app.config.site;
    let Some(address) = Address::parse(&path) else {
        let language = path.split('/').next().and_then(Language::parse).unwrap_or(Language::Fr);
        return response::missing(language, false, site);
    };
    // One address for each page: the first one of a language ends with a slash,
    // the others do not.
    let is_first = path.trim_end_matches('/').len() == 2;
    if is_first != path.ends_with('/') {
        let end = if is_first { "/" } else { "" };
        return response::moved(&format!("/{}{end}", path.trim_end_matches('/')));
    }
    match service::page(&app, address).await {
        Ok(Answer::Page(document)) => response::page(&headers, &document, site),
        Ok(Answer::Moved(path)) => response::moved(&path),
        Ok(Answer::Missing { language, is_gone }) => response::missing(language, is_gone, site),
        Err(error) => error.into_response(),
    }
}

/// A piece of a page, for the web server only. It is empty for an unknown stop:
/// the page then keeps the words of the app.
async fn stop_preview(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let mut response = match preview::stop(&app, id).await? {
        Some(head) => response::text(&headers, HTML, head),
        None => (StatusCode::NOT_FOUND, [(CACHE_CONTROL, "public, max-age=600")]).into_response(),
    };
    response.headers_mut().insert("x-robots-tag", HeaderValue::from_static("noindex"));
    Ok(response)
}

async fn robots_file(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    response::text(&headers, TEXT, robots::robots(&app.config.site))
}

async fn llms_file(State(app): State<Arc<App>>, headers: HeaderMap) -> ApiResult<Response> {
    Ok(response::text(&headers, TEXT, service::llms(&app)?))
}

async fn sitemap_index(State(app): State<Arc<App>>, headers: HeaderMap) -> ApiResult<Response> {
    Ok(response::text(&headers, XML, service::sitemap(&app, None).await?))
}

async fn sitemap_part(
    State(app): State<Arc<App>>,
    Path(part): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let name = part.strip_suffix(".xml").ok_or_else(|| ApiError::not_found("no such list"))?;
    Ok(response::text(&headers, XML, service::sitemap(&app, Some(name.to_owned())).await?))
}
