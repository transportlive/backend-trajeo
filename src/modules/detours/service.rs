//! Chooses the detours to show, and writes them in one language.

use super::dto::Filter;
use super::model::{Announcement, Detour, Gap, Notice, Shown};
use super::response::{
    AnnouncementView, DetourList, DetourView, LineView, NoticeView, PassageView, StopView, WayView,
};
use crate::app::App;
use crate::carriers::model::Alert;
use crate::carriers::selection::Selection;
use crate::core::geo::{BBox, encode_polyline};
use crate::core::http::{ApiError, ApiResult};
use crate::timetable::Timetable;

/// One answer: the network and what is shown on it.
struct Desk<'a> {
    t: &'a Timetable,
    shown: &'a Shown,
    language: &'static str,
    now: i64,
}

fn touches(bbox: &BBox, bounds: [f64; 4]) -> bool {
    let ([west, south, east, north], [w, s, e, n]) = (bbox.0, bounds);
    w <= east && e >= west && s <= north && n >= south
}

impl Desk<'_> {
    fn stop(&self, stop: u32, route_ids: Vec<String>) -> StopView {
        let stop = &self.t.stops[stop as usize];
        StopView {
            id: self.t.text(stop.id).to_owned(),
            name: self.t.text(stop.name).to_owned(),
            lat: stop.lat(),
            lon: stop.lon(),
            route_ids,
        }
    }

    fn notice(&self, alert: &Alert, same_place: bool) -> NoticeView {
        // The app opens this link: nothing but https goes through.
        let url = Some(alert.url.get(self.language)).filter(|u| u.starts_with("https://"));
        NoticeView {
            alert_id: alert.id.clone(),
            carrier_id: alert.carrier,
            header: alert.header.get(self.language).to_owned(),
            description: alert.description.get(self.language).to_owned(),
            language: alert.header.language(self.language),
            url: url.map(str::to_owned),
            same_place,
        }
    }

    fn detour(&self, detour: &Detour, passages: Vec<PassageView>) -> DetourView {
        let ways = detour.ways.iter().map(|way| WayView {
            state: way.state.name(),
            path: encode_polyline(&way.path),
            skipped: encode_polyline(&way.skipped),
            lines: way
                .lines
                .iter()
                .map(|(line, headsign)| LineView {
                    route_id: line.route_id.clone(),
                    direction: line.direction,
                    headsign: headsign.clone(),
                })
                .collect(),
        });
        let notice = |n: &Notice| self.notice(&n.alert, n.is_same_place);
        DetourView {
            id: detour.id.clone(),
            demo: detour.is_demo,
            state: detour.state.name(),
            confidence: if detour.is_confident() { "high" } else { "medium" },
            since: detour.since,
            last_seen: detour.last_seen,
            ended: detour.ended,
            vehicles: detour.trips,
            bounds: detour.bounds,
            ways: ways.collect(),
            stops: detour.stops.iter().map(|s| self.stop(s.stop, s.routes.clone())).collect(),
            notices: detour.notices.iter().map(notice).collect(),
            passages,
        }
    }

    /// Is one of these stops, or of their platforms, among those left out?
    fn expand(&self, stops: &[String]) -> Vec<u32> {
        let found = stops.iter().filter_map(|id| self.t.find_stop(id));
        found.flat_map(|stop| self.t.boarding(stop).into_iter().chain([stop])).collect()
    }

    /// What the trips of the question leave out.
    fn passages(&self, trips: &[String], at: usize) -> Vec<PassageView> {
        let mut found = Vec::new();
        for id in trips {
            let Some(trip) = self.t.find_trip(id) else { continue };
            let index = self.t.trips[trip as usize].pattern;
            let gaps = self.shown.gaps.get(&index).into_iter().flatten();
            found.extend(gaps.filter(|g| g.detour == at).map(|gap| self.passage(id, index, gap)));
        }
        found
    }

    fn passage(&self, trip_id: &str, pattern: u32, gap: &Gap) -> PassageView {
        let pattern = &self.t.patterns[pattern as usize];
        let id = |position: u32| {
            let stop = &self.t.stops[self.t.stop_at(pattern, position) as usize];
            self.t.text(stop.id).to_owned()
        };
        let is_kept = |position: &u32| !gap.missed.contains(position);
        let mut all = (0..pattern.stop_count).filter(is_kept);
        PassageView {
            trip_id: trip_id.to_owned(),
            after_stop_id: all.clone().rfind(|p| self.t.along(pattern, *p) <= gap.from).map(id),
            before_stop_id: all.find(|p| self.t.along(pattern, *p) >= gap.to).map(id),
            missed_stop_ids: gap.missed.iter().map(|p| id(*p)).collect(),
        }
    }

    fn is_selected<'r>(
        &self,
        selection: &Selection,
        mut routes: impl Iterator<Item = &'r str>,
    ) -> bool {
        let is_in =
            |id: &str| self.t.find_route(id).is_some_and(|r| selection.has_route(self.t, r));
        selection.is_everything() || routes.any(is_in)
    }

    fn is_wanted(&self, detour: &Detour, filter: &Filter, stops: &[u32]) -> bool {
        let mut routes =
            detour.ways.iter().flat_map(|w| &w.lines).map(|(line, _)| line.route_id.as_str());
        filter.has_observed
            && filter.bbox.as_ref().is_none_or(|b| touches(b, detour.bounds))
            && (filter.routes.is_empty() || routes.clone().any(|r| is_among(&filter.routes, r)))
            && (filter.stops.is_empty() || detour.stops.iter().any(|s| stops.contains(&s.stop)))
            && self.is_selected(&filter.selection, &mut routes)
    }

    fn announcement(
        &self,
        a: &Announcement,
        filter: &Filter,
        stops: &[u32],
    ) -> Option<AnnouncementView> {
        let routes = a.alert.routes.iter().map(String::as_str);
        let is_near = |bbox: &BBox| {
            let mut places = a.stops.iter().map(|s| &self.t.stops[*s as usize]);
            places.any(|s| bbox.contains(s.lat(), s.lon()))
        };
        let is_wanted = filter.has_announced
            && filter.trips.is_empty()
            && filter.bbox.as_ref().is_none_or(is_near)
            && (filter.routes.is_empty() || routes.clone().any(|r| is_among(&filter.routes, r)))
            && (filter.stops.is_empty() || a.stops.iter().any(|s| stops.contains(s)))
            && self.is_selected(&filter.selection, routes);
        is_wanted.then(|| AnnouncementView {
            notice: self.notice(&a.alert, false),
            since: a.alert.active_since(self.now),
            route_ids: a.alert.routes.clone(),
            stops: a.stops.iter().map(|s| self.stop(*s, Vec::new())).collect(),
        })
    }
}

fn is_among(list: &[String], id: &str) -> bool {
    list.iter().any(|known| known == id)
}

/// A detour is described with the timetable that it was drawn on.
fn with_desk<T>(app: &App, language: &'static str, work: impl FnOnce(Desk) -> T) -> (u64, T)
where
    T: Default,
{
    let (state, shown) = (app.state(), app.detours.shown());
    if shown.timetable != state.timetable.version {
        // For an instant, while a new timetable is put in place.
        return (0, T::default());
    }
    let desk = Desk { t: &state.timetable, shown: &shown, language, now: app.clock.now() };
    (shown.tag, work(desk))
}

/// Changes with the content.
pub fn tag(app: &App) -> u64 {
    app.detours.shown().tag
}

pub fn list(app: &App, filter: &Filter) -> DetourList {
    let work = |desk: Desk| {
        let stops = desk.expand(&filter.stops);
        let mut detours = Vec::new();
        for (at, detour) in desk.shown.detours.iter().enumerate() {
            let passages = desk.passages(&filter.trips, at);
            let is_passed = filter.trips.is_empty() || !passages.is_empty();
            if is_passed && desk.is_wanted(detour, filter, &stops) {
                detours.push(desk.detour(detour, passages));
            }
        }
        let announced = desk.shown.announcements.iter();
        let announced = announced.filter_map(|a| desk.announcement(a, filter, &stops)).collect();
        DetourList { detours, announced }
    };
    with_desk(app, filter.language, work).1
}

pub fn detail(app: &App, id: &str, language: &'static str) -> ApiResult<DetourView> {
    let find = |desk: Desk| {
        let detour = desk.shown.detours.iter().find(|d| d.id == id)?;
        Some(desk.detour(detour, Vec::new()))
    };
    with_desk(app, language, find).1.ok_or_else(|| ApiError::not_found("no such detour now"))
}
