//! Fills a board from the live state. Totals of lines and places: nothing here
//! names a vehicle, but the one of a departure, as in the app.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::value::{RawValue, to_raw_value};

use super::model::{Content, DEPARTURES, Widget};
use super::response::{
    AlertItem, Alerts, Cancelled, CancelledTrip, CarrierCount, Data, Delays, DetourItem, Detours,
    LineDelay, Punctuality, StopName, Vehicles,
};
use super::scope::Scope;
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::http::{ApiError, ApiResult};
use crate::core::time::local_day;
use crate::modules::departures::model::Wanted;
use crate::modules::departures::service::next_departures;
use crate::modules::network::service::route_view;
use crate::modules::network_statistics::service::last_week;
use crate::modules::vehicles::model::LiveState;

/// Seconds. The same words as in the app: late from three minutes on.
const EARLY: i32 = -60;
const LATE: i32 = 180;
const VERY_LATE: i32 = 600;

const LISTED: usize = 8;
const NAMES: usize = 4;
/// Lines whose punctuality is read, one after the other.
const MEASURED_LINES: usize = 10;
/// A cancelled trip stays visible for a while after its time.
const KEEP_CANCELLED: i64 = 600;

struct Desk<'a> {
    app: &'a App,
    state: &'a LiveState,
    scope: Scope,
    now: i64,
    /// Ids named in the answer.
    lines: BTreeSet<String>,
}

impl Desk<'_> {
    fn names<'i>(&mut self, ids: impl Iterator<Item = &'i str>) -> Vec<String> {
        let t = &self.state.timetable;
        let kept: Vec<String> = ids
            .filter(|id| self.scope.has_line_id(t, id))
            .take(LISTED)
            .map(str::to_owned)
            .collect();
        self.lines.extend(kept.iter().cloned());
        kept
    }

    fn vehicles(&self) -> Vehicles {
        let t = &self.state.timetable;
        let mut found = Vehicles::default();
        let mut carriers: BTreeMap<&'static str, u32> = BTreeMap::new();
        for vehicle in self.state.vehicles.iter().filter(|v| self.scope.has_vehicle(t, v)) {
            found.total += 1;
            found.estimated += u32::from(vehicle.is_estimated());
            *carriers.entry(vehicle.carrier).or_default() += 1;
            if let Some(is_near) = self.scope.is_near(vehicle) {
                *found.near.get_or_insert(0) += u32::from(is_near);
            }
        }
        let count = |(carrier_id, vehicles)| CarrierCount { carrier_id, vehicles };
        found.by_carrier = carriers.into_iter().map(count).collect();
        found
    }

    fn delays(&mut self) -> Delays {
        let t = &self.state.timetable;
        let mut found = Delays::default();
        let mut lines: HashMap<u32, Vec<i32>> = HashMap::new();
        for vehicle in self.state.vehicles.iter().filter(|v| self.scope.has_vehicle(t, v)) {
            let Some(delay) = vehicle.delay else { continue };
            found.known += 1;
            *match delay {
                ..EARLY => &mut found.early,
                EARLY..LATE => &mut found.on_time,
                LATE..VERY_LATE => &mut found.late,
                _ => &mut found.very_late,
            } += 1;
            lines.entry(vehicle.route).or_default().push(delay);
        }
        let mut lines: Vec<LineDelay> = lines
            .into_iter()
            .filter_map(|(route, mut delays)| {
                delays.sort_unstable();
                Some(LineDelay {
                    route_id: t.route_id(route)?,
                    vehicles: delays.len() as u32,
                    late: delays.iter().filter(|delay| **delay >= LATE).count() as u32,
                    median_delay: delays[delays.len() / 2],
                })
            })
            .filter(|line| line.late > 0)
            .collect();
        lines.sort_by(|a, b| {
            (b.late, b.median_delay, &a.route_id).cmp(&(a.late, a.median_delay, &b.route_id))
        });
        lines.truncate(LISTED);
        self.lines.extend(lines.iter().map(|line| line.route_id.clone()));
        found.lines = lines;
        found
    }

    fn cancelled(&mut self) -> Cancelled {
        let (state, t) = (self.state, &self.state.timetable);
        let today = local_day(self.now);
        let mut found: Vec<(i64, u32)> = state
            .trips
            .iter()
            .filter(|(_, trip)| trip.cancelled)
            .map(|((trip, day), _)| (state.departure(*trip, *day, 0), *trip))
            .filter(|(at, _)| local_day(*at) == today)
            .filter(|(_, trip)| self.scope.has_line(t, t.pattern_of(*trip).route))
            .collect();
        found.sort_unstable();
        let next = found.iter().filter(|(at, _)| *at >= self.now - KEEP_CANCELLED).take(LISTED);
        let items: Vec<CancelledTrip> = next
            .map(|(scheduled, trip)| {
                let pattern = t.pattern_of(*trip);
                CancelledTrip {
                    route_id: t.route_id(pattern.route).unwrap_or_default(),
                    headsign: t.text(t.trips[*trip as usize].headsign).to_owned(),
                    from: t.text(t.stops[t.stop_at(pattern, 0) as usize].name).to_owned(),
                    scheduled: *scheduled,
                }
            })
            .collect();
        self.lines.extend(items.iter().map(|item| item.route_id.clone()));
        Cancelled { count: found.len(), items }
    }

    fn detours(&mut self) -> Detours {
        let t = &self.state.timetable;
        let shown = self.app.detours.shown();
        if shown.timetable != t.version {
            // For an instant, while a new timetable is put in place.
            return Detours { count: 0, items: Vec::new() };
        }
        let mut found: Vec<_> = shown
            .detours
            .iter()
            .filter(|detour| detour.state.is_current())
            .map(|detour| {
                let lines = detour.ways.iter().flat_map(|way| &way.lines);
                let ids: BTreeSet<&str> = lines.map(|(line, _)| line.route_id.as_str()).collect();
                (detour, ids)
            })
            .filter(|(_, ids)| ids.iter().any(|id| self.scope.has_line_id(t, id)))
            .collect();
        found.sort_by_key(|(detour, _)| Reverse(detour.since));
        let count = found.len();
        let items = found.into_iter().take(LISTED).map(|(detour, ids)| {
            let mut stops: Vec<String> = Vec::new();
            for missed in &detour.stops {
                let name = t.text(t.stops[missed.stop as usize].name);
                if !stops.iter().any(|known| known == name) {
                    stops.push(name.to_owned());
                }
            }
            DetourItem {
                id: detour.id.clone(),
                since: detour.since,
                route_ids: self.names(ids.into_iter()),
                missed_count: stops.len(),
                missed_stops: stops.into_iter().take(NAMES).collect(),
            }
        });
        Detours { items: items.collect(), count }
    }

    fn alerts(&mut self, languages: &[&'static str]) -> Alerts {
        let (t, now) = (&self.state.timetable, self.now);
        let concerns = |alert: &crate::carriers::model::Alert| {
            if !alert.routes.is_empty() {
                return alert.routes.iter().any(|id| self.scope.has_line_id(t, id));
            }
            if alert.stops.is_empty() || self.scope.is_whole() {
                return self.scope.has_carrier(alert.carrier);
            }
            let stops = alert.stops.iter().filter_map(|id| t.find_stop(id));
            stops.flat_map(|stop| t.boarding(stop)).any(|s| self.scope.platforms.contains(&s))
        };
        let state = self.state;
        let mut found: Vec<_> =
            state.alerts.iter().filter(|a| a.is_active(now) && concerns(a)).collect();
        found.sort_by_key(|alert| Reverse(alert.active_since(now)));
        let items = found.iter().take(LISTED).map(|alert| AlertItem {
            id: alert.id.clone(),
            carrier_id: alert.carrier,
            header: alert.header.get(languages[0]).to_owned(),
            language: alert.header.language(languages[0]),
            headers: (languages.iter().filter(|_| languages.len() > 1))
                .map(|l| (*l, alert.header.get(l).to_owned()))
                .collect(),
            route_ids: self.names(alert.routes.iter().map(String::as_str)),
        });
        Alerts { items: items.collect(), count: found.len() }
    }

    /// The whole carriers, or the lines that were picked.
    fn punctuality(
        &mut self,
        (carriers, routes): (&[String], &[String]),
        stop: &AtomicBool,
    ) -> ApiResult<Vec<Punctuality<impl serde::Serialize + use<>>>> {
        let mut found = Vec::new();
        for id in routes.iter().take(MEASURED_LINES) {
            if let Some(week) = last_week(self.app, None, Some(id), stop)? {
                found.push(Punctuality { carrier_id: None, route_id: Some(id.clone()), week });
            }
        }
        self.lines.extend(found.iter().filter_map(|item| item.route_id.clone()));
        for id in carriers.iter().filter(|_| routes.is_empty()) {
            if let Some(week) = last_week(self.app, Some(id), None, stop)? {
                found.push(Punctuality { carrier_id: Some(id.clone()), route_id: None, week });
            }
        }
        Ok(found)
    }
}

/// Everything that a board shows now. Blocking.
pub fn compute(app: &App, content: &Content, stop: &AtomicBool) -> ApiResult<Arc<RawValue>> {
    let state = app.state();
    let t = &state.timetable;
    let scope = Scope::new(t, &app.carriers, content);
    let carriers = scope.carriers(t, &app.carriers);
    let now = app.clock.now();
    for carrier in &carriers {
        app.pulse.look_at(carrier, real_now());
    }
    let mut desk = Desk { app, state: &state, scope, now, lines: BTreeSet::new() };
    let (kind, widgets) = match content {
        Content::Departures { .. } => ("departures", &[Widget::Departures][..]),
        Content::Watch { widgets, .. } => ("watch", widgets.as_slice()),
    };
    let (Content::Departures { language, .. } | Content::Watch { language, .. }) = content;
    let has = |widget: Widget| widgets.contains(&widget);
    let departures = has(Widget::Departures).then(|| {
        let is_line = |route: u32| desk.scope.has_line(t, route);
        let wanted = Wanted {
            platforms: &desk.scope.platforms,
            limit: DEPARTURES,
            is_line: &is_line,
            is_once: true,
        };
        next_departures(&state, now, &wanted)
    });
    let mut stops: BTreeMap<&str, StopName> = BTreeMap::new();
    for departure in departures.iter().flatten() {
        desk.lines.insert(departure.route_id.clone());
        if let Some(stop) = t.find_stop(&departure.stop_id) {
            let place = &t.stops[stop as usize];
            stops.entry(&departure.stop_id).or_insert_with(|| StopName {
                id: departure.stop_id.clone(),
                name: t.text(place.name).to_owned(),
                distance_meters: desk.scope.walk(place.lat(), place.lon()),
            });
        }
    }
    let stops = stops.into_values().collect();
    let vehicles = has(Widget::Vehicles).then(|| desk.vehicles());
    let delays = has(Widget::Delays).then(|| desk.delays());
    let cancelled = has(Widget::Cancelled).then(|| desk.cancelled());
    let detours = has(Widget::Detours).then(|| desk.detours());
    let alerts = has(Widget::Alerts).then(|| desk.alerts(language.shown()));
    let subject = match content {
        Content::Watch { carriers, route_ids, .. } => (carriers.as_slice(), route_ids.as_slice()),
        Content::Departures { .. } => (&[][..], &[][..]),
    };
    let punctuality =
        has(Widget::Punctuality).then(|| desk.punctuality(subject, stop)).transpose()?;
    let is_silent = |id: &&'static str| {
        !state.feeds.iter().any(|feed| feed.carrier == *id && feed.is_fresh(now))
    };
    let lines = desk.lines.iter().filter_map(|id| t.find_route(id));
    let data = Data {
        kind,
        time: now,
        feed_time: state.feed_time,
        demo: app.config.is_demo(),
        silent_carriers: carriers.into_iter().filter(is_silent).collect(),
        missing: desk.scope.missing,
        lines: lines.map(|index| route_view(t, &app.carriers, index)).collect(),
        stops,
        departures,
        vehicles,
        delays,
        cancelled,
        detours,
        alerts,
        punctuality,
    };
    Ok(Arc::from(to_raw_value(&data).map_err(ApiError::internal)?))
}
