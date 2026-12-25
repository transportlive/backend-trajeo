//! HTTP API: the routes of every module, and what runs around each request.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{Method, StatusCode, header};
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::timeout::TimeoutLayer;

use crate::app::App;
use crate::core::http::{ApiError, DEVICE_ID, SERVICE_TIME, error, guard, large};
use crate::modules::*;

/// Enough for every JSON body of the contract.
const BODY_LIMIT: usize = 16 * 1024;

fn cors(app: &App) -> CorsLayer {
    let origins = app.config.cors_origins.clone();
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
    let api = [
        accounts::controller::routes(),
        addresses::controller::routes(),
        admin::controller::routes(),
        alerts::controller::routes(),
        api_tokens::controller::routes(),
        boards::controller::routes(),
        carriers::controller::routes(),
        commute_alerts::controller::routes(),
        commutes::controller::routes(),
        contributions::controller::routes(),
        dashboard::controller::routes(),
        departures::controller::routes(),
        detours::controller::routes(),
        favorites::controller::routes(),
        history::controller::routes(),
        mcp::controller::routes(),
        moderation::controller::routes(),
        network::controller::routes(),
        network_statistics::controller::routes(),
        notifications::controller::routes(),
        open_data::controller::routes(),
        organisations::controller::routes(),
        pages::controller::routes(),
        personal_data::controller::routes(),
        photos::controller::routes(),
        planner::controller::routes(),
        recovery::controller::routes(),
        reports::controller::routes(),
        status::controller::routes(),
        tickets::controller::routes(),
        traffic::controller::routes(),
        vehicles::controller::routes(),
        zones::controller::routes(),
    ];
    let api = api.into_iter().fold(Router::new(), Router::merge);
    let api = api.layer(DefaultBodyLimit::max(BODY_LIMIT));

    let timed = api
        .merge(photos::controller::uploads())
        .layer(axum::middleware::from_fn(large::measure))
        .layer(CompressionLayer::new())
        .layer(axum::middleware::from_fn_with_state(app.core(), large::meter))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::SERVICE_UNAVAILABLE,
            Duration::from_secs(20),
        ));

    // The socket stays outside: no timeout, no compression.
    timed
        .merge(vehicles::controller::socket())
        .fallback(|| async { ApiError::not_found("no such endpoint") })
        .method_not_allowed_fallback(|| async {
            ApiError::new(StatusCode::METHOD_NOT_ALLOWED, "bad_request", "method not allowed")
        })
        .layer(CatchPanicLayer::custom(error::on_panic))
        // Before every route: an API token opens those of its list only.
        .layer(axum::middleware::from_fn_with_state(app.clone(), api_tokens::access::gate))
        .layer(axum::middleware::from_fn_with_state(app.core(), guard::guard))
        .layer(cors(&app))
        // Probes skip limits and logs.
        .merge(status::controller::probes())
        .with_state(app)
}
