//! Chooses the alerts to show.

use std::cmp::Reverse;

use super::dto::AlertFilter;
use super::response::{AlertList, AlertView, alert_view};
use crate::app::App;
use crate::carriers::model::Alert;
use crate::carriers::selection::Selection;
use crate::core::clock::real_now;
use crate::core::http::{ApiError, ApiResult};
use crate::modules::vehicles::model::LiveState;

pub fn alerts_where(
    state: &LiveState,
    now: i64,
    language: &str,
    concerns: impl Fn(&Alert) -> bool,
) -> Vec<AlertView> {
    state
        .alerts
        .iter()
        .filter(|a| a.is_active(now) && concerns(a))
        .map(|a| alert_view(a, language, now))
        .collect()
}

/// An alert has the kinds of the lines that it names. One without any line is
/// about the whole network, or about stops: it is kept.
fn is_in(state: &LiveState, alert: &Alert, selection: &Selection) -> bool {
    let t = &state.timetable;
    let mut routes = alert.routes.iter().filter_map(|id| t.find_route(id)).peekable();
    selection.has_carrier(alert.carrier)
        && (routes.peek().is_none() || routes.any(|r| selection.has_route(t, r)))
}

/// One alert, whatever its period: the app opens it from a link.
pub fn one(app: &App, id: &str, language: &str) -> ApiResult<AlertView> {
    let state = app.state();
    let alert = state.alerts.iter().find(|a| a.id == id);
    let alert = alert.ok_or_else(|| ApiError::not_found("unknown alert"))?;
    Ok(alert_view(alert, language, app.clock.now()))
}

pub fn list(app: &App, filter: &AlertFilter) -> ApiResult<AlertList> {
    let state = app.state();
    let now = app.clock.now();
    let wanted = filter.period()?;
    let selection = filter.selection(&app.carriers)?;
    app.pulse.look(&selection, real_now());
    // An alert names platforms: a station stands for all of its own.
    let stops: Option<Vec<String>> = match &filter.stop_id {
        Some(id) => {
            let t = &state.timetable;
            let index = t.find_stop(id).ok_or_else(|| ApiError::not_found("unknown stop"))?;
            let ids = t.boarding(index).into_iter().chain([index]);
            Some(ids.map(|s| t.text(t.stops[s as usize].id).to_owned()).collect())
        }
        None => None,
    };
    let (offset, limit) = filter.page()?;
    let mut matching: Vec<_> = state
        .alerts
        .iter()
        .filter(|a| wanted(a, now) && is_in(&state, a, &selection))
        .filter(|a| filter.route_id.as_ref().is_none_or(|r| a.routes.contains(r)))
        .filter(|a| stops.as_ref().is_none_or(|s| a.stops.iter().any(|x| s.contains(x))))
        .collect();
    // The latest news first.
    matching.sort_by_key(|a| (Reverse(a.active_since(now)), &a.id));
    let page = matching.iter().skip(offset).take(limit);
    let items: Vec<_> = page.map(|a| alert_view(a, filter.language(), now)).collect();
    let end = offset + items.len();
    let next_cursor = (end < matching.len()).then(|| end.to_string());
    Ok(AlertList { feed_time: state.alerts_time, items, next_cursor })
}
