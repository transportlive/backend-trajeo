//! Chooses the alerts to show.

use std::cmp::Reverse;

use serde_json::{Value, json};

use super::dto::AlertFilter;
use super::response::{AlertView, alert_view};
use crate::app::App;
use crate::carriers::model::Alert;
use crate::core::http::ApiResult;
use crate::modules::network::model::Selection;
use crate::modules::network::service::platforms_of;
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

pub fn list(app: &App, filter: &AlertFilter) -> ApiResult<Value> {
    let state = app.state();
    let now = app.clock.now();
    let wanted = filter.period()?;
    let selection = filter.selection(&app.carriers)?;
    // An alert names platforms: a station stands for all of its own.
    let stops: Option<Vec<String>> = match &filter.stop_id {
        Some(id) => {
            let (index, platforms) = platforms_of(&state, id)?;
            let t = &state.timetable;
            let ids = platforms.into_iter().chain([index]);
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
    let next = (offset + items.len() < matching.len()).then(|| (offset + items.len()).to_string());
    Ok(json!({"feedTime": state.alerts_time, "items": items, "nextCursor": next}))
}
