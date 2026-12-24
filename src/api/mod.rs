//! HTTP API. One module per part of the contract.

mod accounts;
mod contributions;
mod dashboards;
mod error;
mod extract;
mod geocode;
mod history;
mod large;
mod middleware;
mod moderation;
mod network;
mod open;
mod openapi;
mod ops;
mod photos;
mod plan;
mod vehicles;
mod views;
mod ws;
mod zones;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::routing::{delete, get, patch, post, put};
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::timeout::TimeoutLayer;

pub use error::ApiError;

use crate::app::App;

/// Enough for every JSON body of the contract.
const BODY_LIMIT: usize = 16 * 1024;
/// The image, plus the text fields and the multipart envelope.
const PHOTO_BODY_LIMIT: usize = crate::photos::MAX_UPLOAD_BYTES + 16 * 1024;

pub const SERVICE_TIME: HeaderName = HeaderName::from_static("x-service-time");
pub const DEVICE_ID: HeaderName = HeaderName::from_static("x-device-id");

fn cors(app: &App) -> CorsLayer {
    let origins: Vec<HeaderValue> =
        app.config.cors_origins.iter().filter_map(|o| o.parse().ok()).collect();
    // No credentials: authentication never uses cookies.
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::IF_NONE_MATCH,
            DEVICE_ID,
        ])
        .expose_headers([header::ETAG, header::RETRY_AFTER, SERVICE_TIME])
        .max_age(Duration::from_secs(3_600))
}

pub fn router(app: Arc<App>) -> Router {
    let api = Router::new()
        .route("/v1/config", get(ops::config))
        .route("/v1/vehicles", get(vehicles::list))
        .route("/v1/vehicles/{handle}", get(vehicles::detail))
        .route("/v1/routes", get(network::routes))
        .route("/v1/routes/{id}", get(network::route))
        .route("/v1/stops", get(network::stops))
        .route("/v1/stops/{id}", get(network::stop))
        .route("/v1/stops/{id}/departures", get(network::departures))
        .route("/v1/search", get(network::search))
        .route("/v1/geocode", post(geocode::search))
        .route("/v1/geocode/reverse", post(geocode::reverse))
        .route("/v1/alerts", get(network::alerts))
        .route("/v1/history/range", get(history::range))
        .route("/v1/history", get(history::frames))
        .route("/v1/history/zone", post(zones::statistics))
        .route("/v1/history/zone/frames", post(zones::frames))
        .route("/v1/plan", post(plan::plan))
        .route("/v1/auth/register", post(accounts::register))
        .route("/v1/auth/login", post(accounts::login))
        .route("/v1/auth/refresh", post(accounts::refresh))
        .route("/v1/auth/logout", post(accounts::logout))
        .route("/v1/me", get(accounts::me).patch(accounts::update_me).delete(accounts::delete_me))
        .route("/v1/me/export", get(accounts::export))
        .route("/v1/me/favorites", get(accounts::favorites))
        .route(
            "/v1/me/favorites/{kind}/{id}",
            get(accounts::favorite).put(accounts::put_favorite).delete(accounts::delete_favorite),
        )
        .route("/v1/me/devices", post(accounts::add_device).delete(accounts::delete_device))
        .route("/v1/me/progress", get(accounts::progress))
        .route("/v1/me/photos", get(photos::mine))
        .route("/v1/me/zones", get(dashboards::zones).post(dashboards::add_zone))
        .route("/v1/me/zones/{id}", patch(dashboards::change_zone).delete(dashboards::delete_zone))
        .route("/v1/me/commutes", get(dashboards::commutes).post(dashboards::add_commute))
        .route(
            "/v1/me/commutes/{id}",
            patch(dashboards::change_commute).delete(dashboards::delete_commute),
        )
        .route("/v1/me/dashboard", get(dashboards::dashboard).put(dashboards::put_dashboard))
        .route("/v1/me/dashboard/data", get(dashboards::data))
        .route("/v1/reports/crowding", post(contributions::crowding))
        .route("/v1/reports/body", post(contributions::body))
        .route("/v1/photos", get(photos::list))
        .route("/v1/photos/{id}", delete(photos::remove))
        .route("/v1/photos/{id}/{file}", get(photos::image))
        .route("/v1/photos/{id}/flag", post(photos::flag))
        .route("/v1/notices/{id}", get(photos::notice))
        .route("/v1/moderation/photos", get(moderation::photos))
        .route("/v1/moderation/photos/{id}", post(moderation::decide_photo))
        .route("/v1/moderation/photos/{id}/{file}", get(moderation::image))
        .route("/v1/moderation/notices", get(moderation::notices))
        .route("/v1/moderation/notices/{id}", post(moderation::decide_notice))
        .route("/v1/tickets/options", get(ops::tickets))
        .route("/v1/open/stats", get(open::stats))
        .route("/v1/open/datasets", get(open::datasets))
        .route("/v1/open/datasets/{file}", get(open::download))
        .route("/v1/openapi.json", get(openapi::document))
        .layer(DefaultBodyLimit::max(BODY_LIMIT));

    let uploads = Router::new()
        .route("/v1/photos", put(photos::method_hint).post(photos::upload))
        .layer(DefaultBodyLimit::max(PHOTO_BODY_LIMIT));

    let timed = api
        .merge(uploads)
        .layer(axum::middleware::from_fn(large::measure))
        .layer(CompressionLayer::new())
        .layer(axum::middleware::from_fn_with_state(app.clone(), large::meter))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::SERVICE_UNAVAILABLE,
            Duration::from_secs(20),
        ));

    // The socket stays outside: no timeout, no compression.
    timed
        .route("/v1/live", get(ws::live))
        .fallback(|| async { ApiError::not_found("no such endpoint") })
        .method_not_allowed_fallback(|| async {
            ApiError::new(StatusCode::METHOD_NOT_ALLOWED, "bad_request", "method not allowed")
        })
        .layer(CatchPanicLayer::custom(error::on_panic))
        .layer(axum::middleware::from_fn_with_state(app.clone(), middleware::guard))
        .layer(cors(&app))
        // Probes skip limits and logs.
        .route("/healthz", get(ops::healthz))
        .route("/readyz", get(ops::readyz))
        .with_state(app)
}
