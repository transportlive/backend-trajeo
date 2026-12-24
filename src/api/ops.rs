use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::app::App;
use crate::config::{FeedMode, MINIMUM_AGE};
use crate::history::recorder::STEP_SECONDS;
use crate::time::{format_day, local_day};

pub async fn healthz() -> &'static str {
    "ok"
}

/// A feed older than this makes the service "not ready".
const FRESH_SECONDS: i64 = 180;

pub async fn readyz(State(app): State<Arc<App>>) -> (StatusCode, Json<Value>) {
    let state = app.state();
    let now = app.clock.now();
    let age = now - state.feed_time;
    let fresh = age <= FRESH_SECONDS;
    let timetable_valid = local_day(now) <= state.timetable.last_day;
    let status =
        if fresh && timetable_valid { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    let body = json!({
        "timetable": state.timetable.version,
        "timetableValid": timetable_valid,
        "feedFresh": fresh,
        "feedAgeSeconds": (state.feed_time > 0).then_some(age),
        "vehicles": state.vehicles.len(),
        "sockets": app.sockets.load(std::sync::atomic::Ordering::Relaxed),
    });
    (status, Json(body))
}

/// Every open dataset behind the answers, `attribution` included.
fn attributions(app: &App) -> Value {
    json!([
        {
            "id": "network",
            "text": app.attribution(),
            "url": NETWORK_URL,
            "license": "CC BY 4.0",
            "datasetDate": app.dataset_date(),
        },
        {
            "id": "addresses",
            "text": "Adresses : BeSt Address, SPF BOSA et Service public de Wallonie (ICAR), \
                     CC BY 4.0, données modifiées",
            "url": "https://opendata.bosa.be/index.fr.html",
            "license": "CC BY 4.0",
        },
    ])
}

const NETWORK_URL: &str = "https://data.belgianmobility.io/";

pub async fn config(State(app): State<Arc<App>>) -> Json<Value> {
    let state = app.state();
    let t = &state.timetable;
    let mode = match app.config.feed_mode {
        FeedMode::Live => "live",
        FeedMode::Replay => "replay",
    };
    Json(json!({
        "serverTime": app.clock.now(),
        "feedMode": mode,
        "photosEnabled": app.config.photos_enabled,
        "history": {
            "retentionDays": app.config.history_days,
            "stepSeconds": STEP_SECONDS,
            "delayMinutes": app.config.history_delay_minutes,
        },
        "termsVersion": app.config.terms_version,
        "photoLicenseVersion": app.config.photo_license_version,
        "minimumAge": MINIMUM_AGE,
        "mapStyleUrl": app.config.map_style_url,
        "attribution": {
            "text": app.attribution(),
            "url": NETWORK_URL,
            "license": "CC BY 4.0",
            "datasetDate": app.dataset_date(),
        },
        "attributions": attributions(&app),
        "timetable": {
            "version": t.version,
            "from": format_day(t.base_day),
            "to": format_day(t.last_day),
        },
    }))
}

pub async fn tickets(State(app): State<Arc<App>>) -> Json<Value> {
    let tickets = app.tickets.on(local_day(app.clock.now()));
    let mut body = json!(tickets);
    body["officialOnly"] = json!(true);
    Json(body)
}
