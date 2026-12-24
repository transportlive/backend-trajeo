//! Reads routes and stops in the timetable of the live state.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};

use super::dto::StopArea;
use super::model::{Selection, kind_names, vehicle_kind};
use super::response::{RouteList, RouteView, StopView};
use super::search::search as find;
use crate::app::App;
use crate::carriers::Registry;
use crate::carriers::model::Alert;
use crate::core::geo::encode_polyline;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::Rule;
use crate::modules::alerts::service::alerts_where;
use crate::modules::vehicles::model::LiveState;
use crate::timetable::Timetable;
use crate::timetable::model::{NONE, Pattern};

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

pub fn route_id(t: &Timetable, route: u32) -> Option<String> {
    (route != NONE).then(|| t.text(t.routes[route as usize].id).to_owned())
}

/// Route indexes of the ids. Unknown ids simply match nothing.
pub fn route_set(t: &Timetable, ids: &[String]) -> Option<HashSet<u32>> {
    (!ids.is_empty()).then(|| ids.iter().filter_map(|id| t.find_route(id)).collect())
}

/// The platforms behind an id: those of a station, or the stop itself.
pub fn platforms_of(state: &LiveState, id: &str) -> ApiResult<(u32, Vec<u32>)> {
    let t = &state.timetable;
    let index = t.find_stop(id).ok_or_else(|| ApiError::not_found("unknown stop"))?;
    let platforms = match t.platforms(index) {
        [] => vec![index],
        list => list.to_vec(),
    };
    Ok((index, platforms))
}

pub fn routes<'a>(t: &'a Timetable, carriers: &Registry, wanted: &Selection) -> RouteList<'a> {
    let all = (0..t.routes.len() as u32).filter(|r| wanted.has_route(t, *r));
    let items = all.map(|i| route_view(t, carriers, i)).collect();
    RouteList { version: &t.version, items }
}

pub fn route(app: &App, id: &str, language: &str) -> ApiResult<Value> {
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
    let directions: Vec<Value> = directions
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
            json!({
                "directionId": direction,
                "headsign": t.text(t.trips[pattern.first_trip as usize].headsign),
                "shape": t.published_shape(pattern).map(|line| encode_polyline(&line)),
                "stops": stops,
            })
        })
        .collect();
    let now = app.clock.now();
    Ok(json!({
        "feedTime": state.feed_time,
        "route": route_view(t, &app.carriers, index),
        "directions": directions,
        "alerts": alerts_where(&state, now, language, |a| a.routes.iter().any(|r| r == id)),
        "liveVehicles": state.vehicles.iter().filter(|v| v.route == index).count(),
    }))
}

const MAX_STOPS: usize = 500;

pub fn stops(app: &App, area: &StopArea) -> Value {
    let state = app.state();
    let t = &state.timetable;
    let mut found = (0..t.stops.len() as u32).filter(|&i| {
        let stop = &t.stops[i as usize];
        (if stop.is_station == 1 { area.stations } else { area.platforms })
            && area.bbox.contains(stop.lat(), stop.lon())
            && area.selection.has_stop(t, i)
    });
    let items: Vec<_> = found.by_ref().take(MAX_STOPS).map(|i| stop_view(t, i)).collect();
    json!({"items": items, "truncated": found.next().is_some()})
}

pub fn stop(app: &App, id: &str, language: &str) -> ApiResult<Value> {
    let state = app.state();
    let t = &state.timetable;
    let (index, platforms) = platforms_of(&state, id)?;
    let routes: BTreeSet<u32> = platforms
        .iter()
        .flat_map(|&p| t.stop_uses(p))
        .map(|u| t.patterns[u.pattern as usize].route)
        .collect();
    let ids: Vec<&str> =
        platforms.iter().chain([&index]).map(|&p| t.text(t.stops[p as usize].id)).collect();
    let concerns = |a: &Alert| a.stops.iter().any(|s| ids.contains(&s.as_str()));
    Ok(json!({
        "feedTime": state.feed_time,
        "stop": stop_view(t, index),
        "platforms": platforms.iter().map(|&p| stop_view(t, p)).collect::<Vec<_>>(),
        "routes": routes.into_iter().map(|r| route_view(t, &app.carriers, r)).collect::<Vec<_>>(),
        "alerts": alerts_where(&state, app.clock.now(), language, concerns),
    }))
}

pub fn search(app: &App, client: &Client, query: &str, wanted: &Selection) -> ApiResult<Value> {
    let state = app.state();
    let t = &state.timetable;
    client.check(app, Rule::Search)?;
    let found = find(t, query, wanted, 20);
    Ok(json!({
        "routes": found.routes.into_iter().map(|r| route_view(t, &app.carriers, r)).collect::<Vec<_>>(),
        "stops": found.stops.into_iter().map(|s| stop_view(t, s)).collect::<Vec<_>>(),
    }))
}
