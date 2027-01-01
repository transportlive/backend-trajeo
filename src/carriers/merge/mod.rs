//! Joins the timetables of the carriers into one network, with a single index
//! space for search, departures and journeys.

mod walks;

use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};

use crate::core::time::Day;
use crate::timetable::array::Array;
use crate::timetable::build::sorted_by_text;
use crate::timetable::model::*;
use crate::timetable::{Timetable, snapshot};
pub use walks::WALK_DETOUR;

/// Days covered around the one of the merge; the operators publish at most nine
/// months. The dates of one operator never decide for the others.
const DAYS_BEFORE: Day = 60;
const DAYS_AFTER: Day = 339;

/// Changes when the merge itself gives another result.
const REVISION: u8 = 4;

struct Services {
    base_day: Day,
    day_count: u32,
    bits: Array<u32>,
}

/// Adds the parts one after the other: only one is in memory with the network.
pub struct Merger {
    today: Day,
    t: Timetable,
    services: Vec<Services>,
    service_count: u32,
}

impl Merger {
    pub fn new(today: Day) -> Self {
        Self { today, t: Timetable::default(), services: Vec::new(), service_count: 0 }
    }

    /// A part that is refused leaves the network as it was.
    pub fn add(&mut self, part: Timetable) -> Result<()> {
        let t = &mut self.t;
        ensure!(
            t.routes.len() + part.routes.len() < usize::from(u16::MAX),
            "too many routes for the live frame format"
        );
        let words = part.day_count.div_ceil(32);
        ensure!(words > 0 && part.parts.len() == 1, "not the timetable of a carrier");
        let strings = t.strings.append(&part.strings);
        t.search_names.append(&part.search_names);
        t.names.extend(part.names.iter().map(|n| NameIn {
            from: n.from + strings,
            to: n.to + strings,
            ..*n
        }));
        let routes = t.routes.len() as u32;
        let stops = t.stops.len() as u32;
        let patterns = t.patterns.len() as u32;
        let pattern_stops = t.pattern_stops.len() as u32;
        let trips = t.trips.len() as u32;
        let suffixes = t.suffixes.len() as u32;
        let profiles = t.arrivals.len() as u32;
        let shapes = t.shape_ends.len() as u32;
        let first_part = t.parts.len() as u32;

        t.parts.extend(part.parts.iter().map(|p| Part {
            id: p.id + strings,
            version: p.version + strings,
            first_route: p.first_route + routes,
            first_trip: p.first_trip + trips,
            first_suffix: p.first_suffix + suffixes,
            ..*p
        }));
        t.routes.extend(part.routes.iter().map(|r| Route {
            id: r.id + strings,
            short_name: r.short_name + strings,
            long_name: r.long_name + strings,
            part: r.part + first_part,
            ..*r
        }));
        t.stops.extend(part.stops.iter().map(|s| Stop {
            id: s.id + strings,
            name: s.name + strings,
            platform: s.platform + strings,
            parent: if s.parent == NONE { NONE } else { s.parent + stops },
            part: s.part + first_part as u16,
            ..*s
        }));
        let shift = |list: &[u32], by: u32| -> Vec<u32> { list.iter().map(|v| v + by).collect() };
        t.children_ends.extend(shift(&part.children_ends, t.children.len() as u32));
        t.children.extend(shift(&part.children, stops));
        t.patterns.extend(part.patterns.iter().map(|p| Pattern {
            route: p.route + routes,
            shape: p.shape + shapes,
            first_stop: p.first_stop + pattern_stops,
            first_trip: p.first_trip + trips,
            ..*p
        }));
        t.pattern_stops.extend(shift(&part.pattern_stops, stops));
        t.pattern_sequences.extend(&part.pattern_sequences);
        t.pattern_rules.extend(&part.pattern_rules);
        t.pattern_along.extend(&part.pattern_along);
        let is_text = |trip: &Trip| {
            let route = &part.routes[part.patterns[trip.pattern as usize].route as usize];
            part.parts[route.part as usize].suffix_count > 0
        };
        t.trips.extend(part.trips.iter().map(|trip| Trip {
            low: if is_text(trip) { trip.low + suffixes } else { trip.low },
            profile: trip.profile + profiles,
            headsign: trip.headsign + strings,
            pattern: trip.pattern + patterns,
            service: trip.service + self.service_count,
            ..*trip
        }));
        t.trips_by_id.extend(shift(&part.trips_by_id, trips));
        t.suffixes.extend(shift(&part.suffixes, strings));
        t.arrivals.extend(&part.arrivals);
        t.departures.extend(&part.departures);
        t.shape_ends.extend(shift(&part.shape_ends, t.shape_bytes.len() as u32));
        t.shape_bytes.extend(&part.shape_bytes);
        self.service_count += part.service_bits.len() as u32 / words;
        let (base_day, day_count) = (part.base_day, part.day_count);
        self.services.push(Services { base_day, day_count, bits: part.service_bits });
        Ok(())
    }

    pub fn finish(mut self) -> Result<Timetable> {
        ensure!(!self.t.trips.is_empty(), "no timetable at all");
        self.join_calendars();
        let mut t = self.t;
        let mut uses = vec![Vec::new(); t.stops.len()];
        for (index, pattern) in t.patterns.iter().enumerate() {
            let bit = kind_bit(t.routes[pattern.route as usize].kind);
            for (position, i) in pattern.stops().enumerate() {
                let stop = t.pattern_stops[i] as usize;
                uses[stop].push(StopUse { pattern: index as u32, position: position as u32 });
                t.stops[stop].kinds |= bit;
            }
        }
        for list in &uses {
            t.uses.extend(list);
            t.uses_ends.push(t.uses.len() as u32);
        }
        for station in 0..t.stops.len() as u32 {
            let kinds = t.platforms(station).iter().map(|&p| t.stops[p as usize].kinds);
            let kinds = kinds.fold(0, |all, one| all | one);
            t.stops[station as usize].kinds |= kinds;
        }
        walks::add(&mut t);

        let route_text = |i: u32| t.strings.get(t.routes[i as usize].id).to_owned();
        t.routes_by_id = sorted_by_text(t.routes.len(), route_text).into();
        let stop_text = |i: u32| t.strings.get(t.stops[i as usize].id).to_owned();
        t.stops_by_id = sorted_by_text(t.stops.len(), stop_text).into();
        t.version = version_of(&t);
        Ok(t)
    }

    /// Puts all the services on the same days.
    fn join_calendars(&mut self) {
        let t = &mut self.t;
        let (from, to) = (self.today - DAYS_BEFORE, self.today + DAYS_AFTER);
        let spans = self.services.iter().zip(&t.parts).map(|(services, part)| {
            let end = services.base_day.saturating_add_unsigned(services.day_count - 1);
            (services.base_day.max(from), end.min(part.last_day).min(to))
        });
        // A timetable that is over, or whose dates are wrong, has no day at all.
        let spans: Vec<(Day, Day)> = spans.filter(|(first, last)| first <= last).collect();
        t.base_day = spans.iter().map(|span| span.0).min().unwrap_or(self.today);
        t.last_day = spans.iter().map(|span| span.1).max().unwrap_or(self.today);
        t.day_count = (t.last_day - t.base_day + 1) as u32;
        let words = t.day_count.div_ceil(32) as usize;
        let bits = t.service_bits.as_vec();
        bits.reserve(self.service_count as usize * words);
        for services in self.services.drain(..) {
            // Negative for a calendar that begins before the days covered.
            let shift = i64::from(services.base_day) - i64::from(t.base_day);
            let own = |day: usize| usize::try_from(day as i64 - shift).ok();
            for old in services.bits.chunks(services.day_count.div_ceil(32) as usize) {
                let first = bits.len();
                bits.resize(first + words, 0);
                for day in 0..t.day_count as usize {
                    let runs = own(day)
                        .filter(|d| *d < services.day_count as usize)
                        .is_some_and(|d| old[d / 32] >> (d % 32) & 1 == 1);
                    bits[first + day / 32] |= u32::from(runs) << (day % 32);
                }
            }
        }
    }
}

/// The one of the carrier when it is alone, else a digest of them all.
fn version_of(t: &Timetable) -> String {
    let versions: Vec<&str> = t.parts.iter().map(|p| t.text(p.version)).collect();
    if let [only] = versions[..] {
        return only.to_owned();
    }
    let digest = Sha256::digest(format!("{REVISION} {}", versions.join(" ")));
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn merge(parts: Vec<Timetable>, today: Day) -> Result<Timetable> {
    let mut merger = Merger::new(today);
    parts.into_iter().try_for_each(|part| merger.add(part))?;
    merger.finish()
}

/// Merges files. One that is damaged or refused is left out: the other carriers
/// go on.
pub fn merge_files(
    inputs: &[&std::path::Path],
    output: &std::path::Path,
    today: Day,
) -> Result<Timetable> {
    let mut merger = Merger::new(today);
    for input in inputs {
        match snapshot::load(input).and_then(|part| merger.add(part)) {
            Ok(()) => {}
            Err(error) => tracing::warn!(%error, file = %input.display(), "timetable left out"),
        }
    }
    let mut network = merger.finish()?;
    snapshot::save_in_place(&mut network, output)?;
    Ok(network)
}

#[cfg(test)]
mod tests;
