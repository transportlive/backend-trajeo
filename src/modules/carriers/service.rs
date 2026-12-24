//! What is known of each carrier right now.

use super::model::Attribution;
use super::response::{CarrierStatus, CarrierView, FeedView, ValidityView};
use super::response::{attribution, carrier_view};
use crate::app::App;
use crate::carriers::Carrier;
use crate::carriers::model::FeedKind;
use crate::core::http::{ApiError, ApiResult};
use crate::core::time::format_day;
use crate::timetable::Timetable;
use crate::timetable::naming::hash64;

fn dataset_date(t: &Timetable, carrier: &str) -> Option<String> {
    t.part(carrier).map(|part| format_day(part.dataset_day))
}

pub fn list(app: &App) -> Vec<CarrierView> {
    let state = app.state();
    let view = |c: &'static dyn Carrier| {
        carrier_view(c.profile(), dataset_date(&state.timetable, c.profile().id))
    };
    app.carriers.iter().map(view).collect()
}

/// Tag of an answer: changes with its text.
pub fn tag(text: &str) -> String {
    format!("{:016x}", hash64(text.as_bytes()))
}

/// Credit of each carrier, with its id.
pub fn credits(app: &App) -> Vec<(&'static str, Attribution)> {
    let state = app.state();
    let profiles = app.carriers.iter().map(Carrier::profile);
    profiles.map(|p| (p.id, attribution(p, dataset_date(&state.timetable, p.id)))).collect()
}

/// Carriers whose positions are measured, so recorded.
pub fn measured(app: &App) -> Vec<&'static str> {
    let profiles = app.carriers.iter().map(Carrier::profile);
    profiles.filter(|p| p.capabilities.measured_positions).map(|p| p.id).collect()
}

/// For each carrier with measured positions, the seconds between two readings.
pub fn paces(app: &App) -> Vec<(&'static str, Option<u32>)> {
    let pace = |id| app.pulse.of(id).and_then(|beat| beat.period(FeedKind::Positions));
    measured(app).into_iter().map(|id| (id, pace(id))).collect()
}

pub fn status(app: &App, id: &str) -> ApiResult<CarrierStatus> {
    let carrier = app.carriers.get(id).ok_or_else(|| ApiError::not_found("unknown carrier"))?;
    let id = carrier.profile().id;
    let (state, now) = (app.state(), app.clock.now());
    let t = &state.timetable;
    let part = t.part(id);
    let published = |kind| carrier.feeds().iter().any(|f| f.kind == kind);
    let feeds = state.feeds.iter().filter(|f| f.carrier == id && published(f.kind));
    let beat = app.pulse.of(id);
    Ok(CarrierStatus {
        id,
        available: part.is_some(),
        timetable: part.map(|part| ValidityView {
            version: t.text(part.version).to_owned(),
            from: format_day(t.base_day),
            to: format_day(part.last_day),
        }),
        feeds: feeds
            .map(|f| FeedView {
                kind: f.kind.name(),
                feed_time: (f.time > 0).then_some(f.time),
                fresh: f.is_fresh(now),
                refresh_seconds: beat.and_then(|b| b.period(f.kind)),
            })
            .collect(),
        vehicles: state.vehicles.iter().filter(|v| v.carrier == id).count(),
    })
}
