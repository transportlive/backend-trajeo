//! Is the service able to answer, and with which settings.

use std::sync::atomic::Ordering;

use super::response::{
    HistoryView, MapView, Readiness, RefreshView, ServerConfig, ValidityView, attributions,
};
use crate::app::App;
use crate::carriers::model::FeedKind;
use crate::core::config::{FeedMode, MINIMUM_AGE, TrafficMode};
use crate::core::time::{format_day, local_day};
use crate::modules::carriers::service::{credits, paces};
use crate::modules::history::model::STEP_SECONDS;
use crate::timetable::Timetable;

/// West, south, east and north limits of the country. The trains go farther,
/// but nobody wants the map to open on Paris or Amsterdam.
const COUNTRY: [f64; 4] = [2.5, 49.45, 6.45, 51.55];

/// Good as long as one carrier can be shown: the silence of one must not take
/// the others down.
pub fn readiness(app: &App) -> (bool, Readiness) {
    let state = app.state();
    let now = app.clock.now();
    let age = now - state.feed_time;
    let on_map = [FeedKind::Positions, FeedKind::TripUpdates];
    let fresh = state.feeds.iter().any(|f| on_map.contains(&f.kind) && f.is_fresh(now));
    let timetable_valid = state.timetable.parts.iter().any(|p| local_day(now) <= p.last_day);
    let body = Readiness {
        timetable: state.timetable.version.clone(),
        timetable_valid,
        feed_fresh: fresh,
        feed_age_seconds: (state.feed_time > 0).then_some(age.max(0)),
        vehicles: state.vehicles.len(),
        sockets: app.sockets.load(Ordering::Relaxed),
    };
    // Without a true allowance the feeds rest until somebody looks: the timetable is
    // what the service promises then.
    ((fresh || app.pulse.is_on_demand()) && timetable_valid, body)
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

pub fn config(app: &App) -> ServerConfig {
    let state = app.state();
    let t = &state.timetable;
    let mode = match app.config.feed_mode {
        FeedMode::Live => "live",
        FeedMode::Replay => "replay",
    };
    let credits = credits(app);
    ServerConfig {
        server_time: app.clock.now(),
        feed_mode: mode,
        photos_enabled: app.config.photos_enabled,
        traffic_enabled: app.config.traffic == TrafficMode::On,
        mail_enabled: app.post.is_on(),
        history: HistoryView {
            retention_days: app.config.history_days,
            step_seconds: STEP_SECONDS,
            delay_minutes: app.config.history_delay_minutes,
        },
        terms_version: app.config.terms_version.clone(),
        photo_license_version: app.config.photo_license_version.clone(),
        minimum_age: MINIMUM_AGE,
        map_style_url: app.config.map_style_url.clone(),
        web_push_key: app.push.web_key().map(str::to_owned),
        attributions: attributions(&credits),
        attribution: credits.into_iter().next().map(|(_, credit)| credit),
        map: MapView { bounds: bounds(t) },
        timetable: ValidityView {
            version: t.version.clone(),
            from: format_day(t.base_day),
            to: format_day(t.last_day),
        },
        refresh: paces(app)
            .into_iter()
            .map(|(carrier_id, positions_seconds)| RefreshView { carrier_id, positions_seconds })
            .collect(),
    }
}
