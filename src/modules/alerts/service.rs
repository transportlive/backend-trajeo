//! Chooses the alerts to show.

use std::cmp::Reverse;

use super::dto::AlertFilter;
use super::response::{AlertList, AlertView, Disruption, DisruptionList, alert_view};
use crate::app::App;
use crate::carriers::model::Alert;
use crate::carriers::selection::Selection;
use crate::core::clock::real_now;
use crate::core::http::{ApiError, ApiResult};
use crate::core::time::local_day;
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

/// The lines of the timetable among `ids`, in the order asked.
pub fn disruptions(app: &App, ids: &[String]) -> DisruptionList {
    let state = app.state();
    let (t, now) = (&state.timetable, app.clock.now());
    let today = local_day(now);
    let known = ids.iter().filter_map(|id| Some((t.find_route(id)?, id)));
    let mut lines: Vec<(u32, Disruption)> = known
        .map(|(route, id)| (route, Disruption { route_id: id.clone(), alerts: 0, cancelled: 0 }))
        .collect();
    for alert in state.alerts.iter().filter(|alert| alert.is_active(now)) {
        for (_, line) in lines.iter_mut().filter(|(_, l)| alert.routes.contains(&l.route_id)) {
            line.alerts += 1;
        }
    }
    for ((trip, day), _) in state.trips.iter().filter(|(_, trip)| trip.cancelled) {
        let route = t.pattern_of(*trip).route;
        for (_, line) in lines.iter_mut().filter(|(index, _)| *index == route) {
            line.cancelled += u32::from(local_day(state.departure(*trip, *day, 0)) == today);
        }
    }
    let items = lines.into_iter().map(|(_, line)| line).collect();
    DisruptionList { feed_time: state.alerts_time, items }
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
