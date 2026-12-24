//! From "209 m after stop 3518 towards 3520" to a place on the map.

use std::collections::HashMap;

use super::dto::VehicleItem;
use super::model::PROFILE;
use crate::core::geo::{Point5, Track};
use crate::timetable::Timetable;
use crate::timetable::days::DayTrips;

/// The distances of the operator and ours differ a little.
const TOLERANCE_METERS: f64 = 150.0;

/// Lines and stops of the operator under the names that its feeds use.
#[derive(Default)]
pub(super) struct Index {
    version: String,
    /// By number shown on the vehicle: `lineid` is not the route id.
    routes: HashMap<String, u32>,
    /// By number without zeros and letters: 0470F is 470 in the feeds.
    stops: HashMap<String, Vec<u32>>,
    patterns: HashMap<u32, Vec<u32>>,
}

/// `0470F` and `0470` are both `470`.
fn number_of(stop: &str) -> &str {
    stop.trim_start_matches('0').trim_end_matches(|c: char| c.is_ascii_uppercase())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    pub(super) pattern: u32,
    /// Position of the last stop reached.
    pub(super) reached: u32,
    /// Metres after it.
    pub(super) beyond: f64,
    /// Metres from the start of the pattern.
    pub(super) along: f64,
}

impl Index {
    /// Follows the timetable in service.
    pub(super) fn refresh(&mut self, t: &Timetable) {
        if self.version == t.version {
            return;
        }
        *self = Self { version: t.version.clone(), ..Self::default() };
        let Some(part) = t.part(PROFILE.id) else { return };
        for route in part.first_route..part.first_route + part.route_count {
            let name = t.text(t.routes[route as usize].short_name).to_owned();
            self.routes.insert(name, route);
        }
        let carrier = t.routes.get(part.first_route as usize).map(|r| r.part);
        for (index, stop) in (0u32..).zip(&t.stops) {
            if Some(u32::from(stop.part)) == carrier && stop.is_station == 0 {
                let local = t.text(stop.id).rsplit(':').next().unwrap_or_default();
                self.stops.entry(number_of(local).to_owned()).or_default().push(index);
            }
        }
        for (index, pattern) in (0u32..).zip(&t.patterns) {
            if (part.first_route..part.first_route + part.route_count).contains(&pattern.route) {
                self.patterns.entry(pattern.route).or_default().push(index);
            }
        }
    }

    pub(super) fn route(&self, line: &str) -> Option<u32> {
        self.routes.get(line).copied()
    }

    pub(super) fn stops(&self, point: &str) -> &[u32] {
        self.stops.get(number_of(point)).map_or(&[], Vec::as_slice)
    }

    /// The variant of the line that explains the vehicle best: the right
    /// terminus, a distance that fits, then the most trips of the day.
    pub(super) fn place(
        &self,
        t: &Timetable,
        trips: &DayTrips,
        route: u32,
        item: &VehicleItem,
    ) -> Option<Place> {
        if !(0.0..=50_000.0).contains(&item.distance_from_point) {
            return None;
        }
        let points = self.stops(&item.point_id);
        let ends = self.stops(&item.direction_id);
        let same_name = |a: u32, b: u32| t.stops[a as usize].name == t.stops[b as usize].name;
        let mut best: Option<((u32, bool, usize, u32), Place)> = None;
        for &index in self.patterns.get(&route)? {
            let pattern = &t.patterns[index as usize];
            let last = t.stop_at(pattern, pattern.stop_count - 1);
            let terminus = if ends.contains(&last) {
                2
            } else {
                u32::from(ends.iter().any(|&end| same_name(end, last)))
            };
            for reached in 0..pattern.stop_count {
                if !points.contains(&t.stop_at(pattern, reached)) {
                    continue;
                }
                let start = t.along(pattern, reached);
                let end = t.along(pattern, (reached + 1).min(pattern.stop_count - 1));
                let fits = item.distance_from_point <= end - start + TOLERANCE_METERS;
                let beyond = item.distance_from_point.min(end - start);
                let place = Place { pattern: index, reached, beyond, along: start + beyond };
                let rank = (terminus, fits, trips.of(index).len(), pattern.trip_count);
                if best.as_ref().is_none_or(|(r, _)| rank > *r) {
                    best = Some((rank, place));
                }
            }
        }
        best.map(|(_, place)| place)
    }
}

/// Distance of a place along another variant of the line, when it passes there.
pub(super) fn along_other(t: &Timetable, place: &Place, other: u32) -> Option<f64> {
    if place.pattern == other {
        return Some(place.along);
    }
    let stop = t.stop_at(&t.patterns[place.pattern as usize], place.reached);
    let pattern = &t.patterns[other as usize];
    let at = (0..pattern.stop_count).find(|&p| t.stop_at(pattern, p) == stop)?;
    Some(t.along(pattern, at) + place.beyond)
}

/// Coordinates and heading.
pub(super) fn on_map(t: &Timetable, place: &Place) -> Option<(Point5, u16)> {
    let pattern = &t.patterns[place.pattern as usize];
    Track::new(&t.shape(pattern.shape)).at(place.along)
}

#[cfg(test)]
mod tests {
    use super::number_of;

    #[test]
    fn stop_numbers_lose_zeros_and_letters() {
        assert_eq!(
            (number_of("0470F"), number_of("470"), number_of("1926B")),
            ("470", "470", "1926")
        );
        assert_eq!((number_of(""), number_of("F")), ("", ""));
    }
}
