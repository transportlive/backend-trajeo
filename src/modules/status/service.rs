//! Is the service able to answer, and with which settings.

use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use super::response::attributions;
use crate::app::App;
use crate::carriers::model::FeedKind;
use crate::core::config::{FeedMode, MINIMUM_AGE};
use crate::core::time::{format_day, local_day};
use crate::modules::carriers::service::credits;
use crate::modules::history::block::STEP_SECONDS;
use crate::timetable::Timetable;

/// West, south, east and north limits of the country. The trains go farther,
/// but nobody wants the map to open on Paris or Amsterdam.
const COUNTRY: [f64; 4] = [2.5, 49.45, 6.45, 51.55];

/// Good as long as one carrier can be shown: the silence of one must not take
/// the others down.
pub fn readiness(app: &App) -> (bool, Value) {
    let state = app.state();
    let now = app.clock.now();
    let age = now - state.feed_time;
    let on_map = [FeedKind::Positions, FeedKind::TripUpdates];
    let fresh = state.feeds.iter().any(|f| on_map.contains(&f.kind) && f.is_fresh(now));
    let timetable_valid = state.timetable.parts.iter().any(|p| local_day(now) <= p.last_day);
    let body = json!({
        "timetable": state.timetable.version,
        "timetableValid": timetable_valid,
        "feedFresh": fresh,
        "feedAgeSeconds": (state.feed_time > 0).then_some(age.max(0)),
        "vehicles": state.vehicles.len(),
        "sockets": app.sockets.load(Ordering::Relaxed),
    });
    (fresh && timetable_valid, body)
}

/// Where the stops are, inside the country.
fn bounds(t: &Timetable) -> [f64; 4] {
    let [west, south, east, north] = COUNTRY;
    let inside = t.stops.iter().map(|s| (s.lon(), s.lat()));
    let inside = inside.filter(|(x, y)| (west..=east).contains(x) && (south..=north).contains(y));
    let found = inside.fold(None, |found: Option<[f64; 4]>, (x, y)| {
        let [a, b, c, d] = found.unwrap_or([x, y, x, y]);
        Some([a.min(x), b.min(y), c.max(x), d.max(y)])
    });
    found.unwrap_or(COUNTRY)
}

pub fn config(app: &App) -> Value {
    let state = app.state();
    let t = &state.timetable;
    let mode = match app.config.feed_mode {
        FeedMode::Live => "live",
        FeedMode::Replay => "replay",
    };
    let credits = credits(app);
    json!({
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
        "attribution": credits.first().map(|(_, credit)| credit),
        "attributions": attributions(&credits),
        "map": {"bounds": bounds(t)},
        "timetable": {
            "version": t.version,
            "from": format_day(t.base_day),
            "to": format_day(t.last_day),
        },
    })
}
