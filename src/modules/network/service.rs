//! Reads routes and stops in the timetable of the live state.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::Serialize;

use super::dto::StopArea;
use super::response::{
    DirectionView, NameList, RouteDetail, RouteList, RouteShapes, RouteView, SearchResult,
    ShapeList, StopDetail, StopList, StopView,
};
use super::search::search as find;
use crate::app::App;
use crate::carriers::Registry;
use crate::carriers::model::Alert;
use crate::carriers::selection::{Selection, kind_names, vehicle_kind};
use crate::core::geo::encode_polyline;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::limits::rate::Rule;
use crate::modules::alerts::service::alerts_where;
use crate::timetable::Timetable;
use crate::timetable::model::{LANGUAGES, NONE, Pattern};

pub fn route_view(t: &Timetable, carriers: &Registry, index: u32) -> RouteView {
    let route = &t.routes[index as usize];
    RouteView {
        index,
        id: t.text(route.id).to_owned(),
        carrier_id: t.carrier_of(route).to_owned(),
        short_name: t.text(route.short_name).to_owned(),
        long_name: t.text(route.long_name).to_owned(),
        color: format!("{:06X}", route.color),
        text_color: format!("{:06X}", route.text_color),
        route_type: route.kind,
        kind: vehicle_kind(route.kind),
        area: carriers.area(t, index),
    }
}

pub fn stop_view(t: &Timetable, index: u32) -> StopView {
    let stop = &t.stops[index as usize];
    StopView {
        id: t.text(stop.id).to_owned(),
        carrier_id: t.text(t.parts[stop.part as usize].id).to_owned(),
        name: t.text(stop.name).to_owned(),
        lat: stop.lat(),
        lon: stop.lon(),
        kind: if stop.is_station == 1 { "station" } else { "stop" },
        kinds: kind_names(stop.kinds),
        parent_id: (stop.parent != NONE)
            .then(|| t.text(t.stops[stop.parent as usize].id).to_owned()),
        wheelchair: stop.wheelchair,
        platform: Some(t.text(stop.platform)).filter(|p| !p.is_empty()).map(str::to_owned),
        sequence: None,
    }
}

pub fn routes<'a>(t: &'a Timetable, carriers: &Registry, wanted: &Selection) -> RouteList<'a> {
    let all = (0..t.routes.len() as u32).filter(|r| wanted.has_route(t, *r));
    let items = all.map(|i| route_view(t, carriers, i)).collect();
    RouteList { version: &t.version, items }
}

/// Two carriers may call by two names what has only one in the first language: it
/// keeps that one.
pub fn names<'a>(t: &'a Timetable, language: &'static str) -> NameList<'a> {
    let mut found: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    let is_wanted = |code: u32| LANGUAGES.get(code as usize) == Some(&language);
    for name in t.names.iter().filter(|n| is_wanted(n.language)) {
        let to = t.text(name.to);
        let kept = found.entry(t.text(name.from)).or_insert(Some(to));
        if *kept != Some(to) {
            *kept = None;
        }
    }
    let names = found.into_iter().filter_map(|(from, to)| Some((from, to?))).collect();
    NameList { language, names }
}

pub fn route(app: &App, id: &str, language: &str) -> ApiResult<impl Serialize + use<>> {
    let state = app.state();
    let t = &state.timetable;
    let index = t.find_route(id).ok_or_else(|| ApiError::not_found("unknown route"))?;

    // The variant with the most trips stands for each direction.
    let mut main: HashMap<u32, u32> = HashMap::new();
    for (i, pattern) in t.patterns.iter().enumerate().filter(|(_, p)| p.route == index) {
        let best = main.entry(pattern.direction).or_insert(i as u32);
        let rank = |p: &Pattern| (p.trip_count, p.stop_count);
        if rank(pattern) > rank(&t.patterns[*best as usize]) {
            *best = i as u32;
        }
    }
    let mut directions: Vec<(u32, u32)> = main.into_iter().collect();
    directions.sort_unstable();
    let directions = directions
        .into_iter()
        .map(|(direction, pattern)| {
            let pattern = &t.patterns[pattern as usize];
            let stops: Vec<_> = (0..pattern.stop_count)
                .map(|position| {
                    let at = (pattern.first_stop + position) as usize;
                    let mut view = stop_view(t, t.pattern_stops[at]);
                    view.sequence = Some(u32::from(t.pattern_sequences[at]));
                    view
                })
                .collect();
            DirectionView {
                direction_id: direction,
                headsign: t.text(t.trips[pattern.first_trip as usize].headsign).to_owned(),
                shape: t.published_shape(pattern).map(|line| encode_polyline(&line)),
                stops,
            }
        })
        .collect();
    let now = app.clock.now();
    Ok(RouteDetail {
        feed_time: state.feed_time,
        route: route_view(t, &app.carriers, index),
        directions,
        alerts: alerts_where(&state, now, language, |a| a.routes.iter().any(|r| r == id)),
        live_vehicles: state.vehicles.iter().filter(|v| v.route == index).count(),
    })
}

/// Variants of a line that are sent: a few lines have dozens, for a trip or two each.
const MAX_SHAPES: usize = 32;

/// Every way that the vehicles of these lines take, to draw them on their street.
/// Unknown lines are left out.
pub fn shapes(t: &Timetable, ids: Vec<String>) -> ShapeList {
    let wanted: BTreeMap<u32, String> =
        ids.into_iter().filter_map(|id| Some((t.find_route(&id)?, id))).collect();
    let mut trips: BTreeMap<u32, BTreeMap<u32, u32>> = BTreeMap::new();
    for pattern in t.patterns.iter().filter(|p| p.is_straight == 0) {
        if wanted.contains_key(&pattern.route) {
            *trips.entry(pattern.route).or_default().entry(pattern.shape).or_default() +=
                pattern.trip_count;
        }
    }
    let items = wanted.into_iter().map(|(route, route_id)| {
        let mut ways: Vec<(u32, u32)> =
            trips.remove(&route).unwrap_or_default().into_iter().collect();
        ways.sort_unstable_by_key(|&(shape, count)| (std::cmp::Reverse(count), shape));
        ways.truncate(MAX_SHAPES);
        let shapes = ways.iter().map(|&(shape, _)| encode_polyline(&t.shape(shape))).collect();
        RouteShapes { route_id, shapes }
    });
    ShapeList { items: items.collect() }
}

const MAX_STOPS: usize = 500;

pub fn stops(app: &App, area: &StopArea) -> StopList {
    let state = app.state();
    let t = &state.timetable;
    let mut found = (0..t.stops.len() as u32).filter(|&i| {
        let stop = &t.stops[i as usize];
        let is_place = stop.parent == NONE;
        ((area.stations && is_place) || (area.platforms && stop.is_station == 0))
            && area.bbox.contains(stop.lat(), stop.lon())
            && area.selection.has_stop(t, i)
    });
    let items = found.by_ref().take(MAX_STOPS).map(|i| stop_view(t, i)).collect();
    StopList { items, truncated: found.next().is_some() }
}

pub fn stop(app: &App, id: &str, language: &str) -> ApiResult<impl Serialize + use<>> {
    let state = app.state();
    let t = &state.timetable;
    let index = t.find_stop(id).ok_or_else(|| ApiError::not_found("unknown stop"))?;
    let platforms = t.boarding(index);
    let routes: BTreeSet<u32> = platforms
        .iter()
        .flat_map(|&p| t.stop_uses(p))
        .map(|u| t.patterns[u.pattern as usize].route)
        .collect();
    let ids: Vec<&str> =
        platforms.iter().chain([&index]).map(|&p| t.text(t.stops[p as usize].id)).collect();
    let concerns = |a: &Alert| a.stops.iter().any(|s| ids.contains(&s.as_str()));
    Ok(StopDetail {
        feed_time: state.feed_time,
        stop: stop_view(t, index),
        platforms: platforms.iter().map(|&p| stop_view(t, p)).collect(),
        routes: routes.into_iter().map(|r| route_view(t, &app.carriers, r)).collect(),
        alerts: alerts_where(&state, app.clock.now(), language, concerns),
    })
}

/// Reads every name: some milliseconds, away from the threads that serve everyone.
pub async fn search(
    app: &Arc<App>,
    client: &Client,
    query: &str,
    wanted: Selection,
) -> ApiResult<SearchResult> {
    client.check(app, Rule::Search)?;
    let state = app.state();
    let (shared, query) = (app.clone(), query.to_owned());
    let work = move |_: &AtomicBool| {
        let t = &state.timetable;
        let found = find(t, &shared.search_index.of(t), &query, &wanted, 20);
        (found, state)
    };
    let done = app.search_slots.try_run(PATIENCE, work).await?;
    let (found, state) = done.ok_or_else(ApiError::busy)?;
    let t = &state.timetable;
    Ok(SearchResult {
        routes: found.routes.into_iter().map(|r| route_view(t, &app.carriers, r)).collect(),
        stops: found.stops.into_iter().map(|s| stop_view(t, s)).collect(),
    })
}
