//! What a board is about, in the timetable of the moment.

use std::collections::{BTreeSet, HashSet};

use super::model::{Area, Content, MAX_PLATFORMS, Place};
use crate::carriers::Registry;
use crate::carriers::selection::Selection;
use crate::core::circle::Circle;
use crate::core::geo::distance;
use crate::core::http::{ApiError, ApiResult};
use crate::modules::vehicles::model::LiveVehicle;
use crate::timetable::Timetable;
use crate::timetable::model::NONE;

/// Lines and places by index. An id that has left the timetable is only counted.
#[derive(Default)]
pub struct Scope {
    selection: Selection,
    /// The lines that count; `None`: all those of the selection.
    lines: Option<HashSet<u32>>,
    /// The person picked the lines: their vehicles count wherever they are.
    has_picked_lines: bool,
    circle: Option<Circle>,
    centre: Option<(f64, f64)>,
    /// Where departures are read, the preferred platform first.
    pub platforms: Vec<u32>,
    /// Ids of the board that mean nothing now.
    pub missing: usize,
}

/// The nearest platforms with a service, up to a limit.
fn around(t: &Timetable, circle: &Circle, (lat, lon): (f64, f64)) -> Vec<(u32, f64)> {
    let all = (0..t.stops.len() as u32).filter(|&index| {
        let stop = &t.stops[index as usize];
        stop.is_station == 0 && circle.contains(stop.lat(), stop.lon())
    });
    let far = |index: u32| {
        let stop = &t.stops[index as usize];
        distance(lat, lon, stop.lat(), stop.lon())
    };
    let mut found: Vec<(u32, f64)> =
        all.filter(|index| !t.stop_uses(*index).is_empty()).map(|i| (i, far(i))).collect();
    found.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    found
}

fn lines_at(t: &Timetable, stops: impl Iterator<Item = u32>) -> HashSet<u32> {
    stops.flat_map(|s| t.stop_uses(s)).map(|u| t.patterns[u.pattern as usize].route).collect()
}

const STEP: f64 = 50.0;

/// The middle of the square that holds this place.
fn coarse(lat: f64, lon: f64) -> (f64, f64) {
    // Degrees for `STEP` in Belgium.
    const LAT: f64 = 0.000_45;
    const LON: f64 = 0.000_7;
    (((lat / LAT).floor() + 0.5) * LAT, ((lon / LON).floor() + 0.5) * LON)
}

impl Scope {
    pub fn new(t: &Timetable, carriers: &Registry, content: &Content) -> Self {
        match content {
            Content::Departures { place, route_ids, kinds, .. } => {
                let mut scope = Self::of(t, carriers, &[], route_ids, kinds);
                match place {
                    Place::Stops { stop_ids } => scope.add_stops(t, stop_ids),
                    Place::Area(area) => {
                        let found = scope.set_area(t, area);
                        scope.platforms =
                            found.into_iter().take(MAX_PLATFORMS).map(|(stop, _)| stop).collect();
                    }
                }
                scope
            }
            Content::Watch { carriers: names, route_ids, stop_ids, area, .. } => {
                let mut scope = Self::of(t, carriers, names, route_ids, &[]);
                scope.add_stops(t, stop_ids);
                let near = area.as_ref().map(|area| scope.set_area(t, area));
                if let Some(near) = near.as_ref().filter(|_| stop_ids.is_empty()) {
                    scope.platforms = near.iter().take(MAX_PLATFORMS).map(|(s, _)| *s).collect();
                }
                if !scope.has_picked_lines {
                    // The lines that stop there, or else at the chosen stops.
                    scope.lines = match near {
                        Some(near) => Some(lines_at(t, near.into_iter().map(|(stop, _)| stop))),
                        None if names.is_empty() => {
                            Some(lines_at(t, scope.platforms.iter().copied()))
                        }
                        None => None,
                    };
                }
                scope
            }
        }
    }

    fn of(
        t: &Timetable,
        carriers: &Registry,
        names: &[String],
        routes: &[String],
        kinds: &[String],
    ) -> Self {
        let found: HashSet<u32> = routes.iter().filter_map(|id| t.find_route(id)).collect();
        Self {
            selection: Selection::lenient(carriers, names, kinds),
            missing: routes.len().saturating_sub(found.len()),
            has_picked_lines: !routes.is_empty(),
            lines: (!routes.is_empty()).then_some(found),
            ..Self::default()
        }
    }

    fn add_stops(&mut self, t: &Timetable, ids: &[String]) {
        for id in ids {
            match t.find_stop(id) {
                Some(stop) => {
                    for platform in t.boarding(stop) {
                        if !self.platforms.contains(&platform) {
                            self.platforms.push(platform);
                        }
                    }
                }
                None => self.missing += 1,
            }
        }
    }

    /// Everything is measured from the middle of a square of about 50 m: whatever a
    /// screen shows, and however many stops it lists, nobody learns more than the square
    /// from it.
    fn set_area(&mut self, t: &Timetable, area: &Area) -> Vec<(u32, f64)> {
        let (lat, lon) = coarse(area.lat, area.lon);
        self.circle = Circle::new(lat, lon, area.radius_meters);
        self.centre = Some((lat, lon));
        self.circle.map_or(Vec::new(), |circle| around(t, &circle, (lat, lon)))
    }

    /// Metres from the centre of the area, to the nearest 50.
    pub fn walk(&self, lat: f64, lon: f64) -> Option<u32> {
        self.centre.map(|(a, b)| (distance(a, b, lat, lon) / STEP).round() as u32 * STEP as u32)
    }

    pub fn has_line(&self, t: &Timetable, route: u32) -> bool {
        self.selection.has_route(t, route)
            && self.lines.as_ref().is_none_or(|lines| lines.contains(&route))
    }

    pub fn has_line_id(&self, t: &Timetable, id: &str) -> bool {
        t.find_route(id).is_some_and(|route| self.has_line(t, route))
    }

    /// A vehicle counts on its line. Without picked lines, an area holds only what is
    /// inside.
    pub fn has_vehicle(&self, t: &Timetable, vehicle: &LiveVehicle) -> bool {
        let is_known = if vehicle.route == NONE {
            // On no line of the timetable: only the whole carrier counts it.
            self.lines.is_none() && self.selection.has_carrier(vehicle.carrier)
        } else {
            self.has_line(t, vehicle.route)
        };
        is_known && (self.has_picked_lines || self.is_near(vehicle).unwrap_or(true))
    }

    /// `None` without an area.
    pub fn is_near(&self, vehicle: &LiveVehicle) -> Option<bool> {
        self.circle.map(|circle| circle.contains(vehicle.lat(), vehicle.lon()))
    }

    pub fn has_carrier(&self, id: &str) -> bool {
        self.selection.has_carrier(id)
    }

    /// The whole of some carriers, and not a part of their network.
    pub fn is_whole(&self) -> bool {
        self.lines.is_none()
    }

    /// The carriers whose feeds matter.
    pub fn carriers(&self, t: &Timetable, registry: &Registry) -> BTreeSet<&'static str> {
        let used: HashSet<&str> = match &self.lines {
            Some(lines) => {
                let lines = lines.iter().filter(|route| self.has_line(t, **route));
                lines.map(|route| t.carrier_of(&t.routes[*route as usize])).collect()
            }
            None if self.platforms.is_empty() => HashSet::new(),
            None => {
                let parts = self.platforms.iter().map(|s| t.stops[*s as usize].part as usize);
                parts.map(|part| t.text(t.parts[part].id)).collect()
            }
        };
        let is_named = self.lines.is_none() && self.platforms.is_empty();
        let all = registry.iter().map(|carrier| carrier.profile().id);
        all.filter(|id| self.selection.has_carrier(id) && (is_named || used.contains(id))).collect()
    }
}

/// Refuses what does not exist now: a mistake is seen while the board is made, not
/// on the wall.
pub fn check(t: &Timetable, carriers: &Registry, content: &Content) -> ApiResult<()> {
    let (names, routes, stops, kinds): (&[String], _, &[String], &[String]) = match content {
        Content::Departures { place, route_ids, kinds, .. } => match place {
            Place::Stops { stop_ids } => (&[], route_ids, stop_ids, kinds),
            Place::Area(_) => (&[], route_ids, &[], kinds),
        },
        Content::Watch { carriers, route_ids, stop_ids, .. } => {
            (carriers, route_ids, stop_ids, &[])
        }
    };
    Selection::new(carriers, names, kinds)?;
    if let Some(id) = routes.iter().find(|id| t.find_route(id).is_none()) {
        return Err(ApiError::missing("unknown_line", format!("unknown line {id}")));
    }
    if let Some(id) = stops.iter().find(|id| t.find_stop(id).is_none()) {
        return Err(ApiError::missing("unknown_stop", format!("unknown stop {id}")));
    }
    Ok(())
}
