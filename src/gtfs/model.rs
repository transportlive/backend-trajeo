//! Compact timetable. Flat arrays with offsets, no allocation per object.
//!
//! A *pattern* is a unique (route, direction, shape, stop list, rules). Its trips
//! are stored together, sorted by start time. A trip points to a *profile*:
//! arrival and departure offsets shared by all trips with the same rhythm.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};

use crate::geo::{Point5, decode_shape};
use crate::time::Day;

pub const NONE: u32 = u32::MAX;

#[derive(Default)]
pub struct Strings {
    pub bytes: Vec<u8>,
    /// End offset of each string; the start is the previous end.
    pub ends: Vec<u32>,
}

impl Strings {
    pub fn get(&self, index: u32) -> &str {
        let index = index as usize;
        let Some(&end) = self.ends.get(index) else { return "" };
        let start = if index == 0 { 0 } else { self.ends[index - 1] };
        std::str::from_utf8(&self.bytes[start as usize..end as usize]).unwrap_or("")
    }

    pub fn push(&mut self, text: &str) -> u32 {
        self.bytes.extend_from_slice(text.as_bytes());
        self.ends.push(self.bytes.len() as u32);
        self.ends.len() as u32 - 1
    }
}

#[derive(Clone, Copy, Pod, Zeroable, Default)]
#[repr(C)]
pub struct Route {
    pub id: u32,
    pub short_name: u32,
    pub long_name: u32,
    pub color: u32,
    pub text_color: u32,
    pub kind: u32,
}

#[derive(Clone, Copy, Pod, Zeroable, Default)]
#[repr(C)]
pub struct Stop {
    pub id: u32,
    pub name: u32,
    pub platform: u32,
    /// Index of the parent station, or `NONE`.
    pub parent: u32,
    /// Degrees x 1e6.
    pub lat: i32,
    pub lon: i32,
    pub is_station: u16,
    pub wheelchair: u16,
}

impl Stop {
    pub fn lat(&self) -> f64 {
        f64::from(self.lat) / 1e6
    }

    pub fn lon(&self) -> f64 {
        f64::from(self.lon) / 1e6
    }

    pub fn point(&self) -> Point5 {
        Point5::from_degrees(self.lat(), self.lon())
    }
}

#[derive(Clone, Copy, Pod, Zeroable, Default)]
#[repr(C)]
pub struct Pattern {
    pub route: u32,
    pub shape: u32,
    pub first_stop: u32,
    pub stop_count: u32,
    pub first_trip: u32,
    pub trip_count: u32,
    pub direction: u32,
}

impl Pattern {
    pub fn stops(&self) -> Range<usize> {
        self.first_stop as usize..(self.first_stop + self.stop_count) as usize
    }

    pub fn trips(&self) -> Range<u32> {
        self.first_trip..self.first_trip + self.trip_count
    }
}

#[derive(Clone, Copy, Pod, Zeroable, Default)]
#[repr(C)]
pub struct Trip {
    /// Numeric prefix of the id. Not unique alone: the suffix completes it.
    pub number: u32,
    /// Seconds from the service day origin to the first arrival.
    pub start: u32,
    /// Offset of the profile in `arrivals` and `departures`.
    pub profile: u32,
    pub headsign: u32,
    pub pattern: u32,
    pub suffix: u16,
    pub service: u16,
}

#[derive(Clone, Copy, Pod, Zeroable, Default)]
#[repr(C)]
pub struct StopUse {
    pub pattern: u32,
    pub position: u32,
}

#[derive(Clone, Copy, Pod, Zeroable, Default)]
#[repr(C)]
pub struct Transfer {
    pub to: u32,
    /// Walking distance in metres, detour included.
    pub meters: u32,
}

/// Bits of `pattern_rules`.
pub const NO_PICKUP: u8 = 1;
pub const NO_DROP_OFF: u8 = 2;

/// Value of `Trip::number` when the id is not `<number>-<suffix>`; the suffix
/// then holds the whole id.
pub const NO_NUMBER: u32 = u32::MAX;

#[derive(Default)]
pub struct Timetable {
    pub strings: Strings,
    /// Changes whenever the content changes; validity token for route indexes.
    pub version: String,
    pub dataset_day: Day,
    /// First day covered by `service_bits`, and number of days.
    pub base_day: Day,
    pub day_count: u32,
    pub last_day: Day,

    pub routes: Vec<Route>,
    /// Route indexes sorted by id.
    pub routes_by_id: Vec<u32>,
    pub stops: Vec<Stop>,
    pub stops_by_id: Vec<u32>,
    /// Platforms of each station.
    pub children_ends: Vec<u32>,
    pub children: Vec<u32>,
    /// Accent-free lower-case names, same index as `stops`.
    pub search_names: Strings,

    pub patterns: Vec<Pattern>,
    pub pattern_stops: Vec<u32>,
    pub pattern_sequences: Vec<u16>,
    pub pattern_rules: Vec<u8>,
    /// Distance along the simplified shape, decimetres.
    pub pattern_along: Vec<u32>,
    pub uses_ends: Vec<u32>,
    pub uses: Vec<StopUse>,

    pub trips: Vec<Trip>,
    /// Trip indexes sorted by (number, suffix).
    pub trips_by_id: Vec<u32>,
    pub suffixes: Vec<u32>,
    pub arrivals: Vec<u16>,
    pub departures: Vec<u16>,
    pub service_bits: Vec<u32>,

    pub shape_ends: Vec<u32>,
    pub shape_bytes: Vec<u8>,
    pub transfer_ends: Vec<u32>,
    pub transfers: Vec<Transfer>,
}

fn row(ends: &[u32], index: u32) -> Range<usize> {
    let index = index as usize;
    let start = if index == 0 { 0 } else { ends[index - 1] };
    start as usize..ends[index] as usize
}

/// Splits `58083581-H_2027-Mercredi-01` into its number and suffix.
pub fn split_trip_id(id: &str) -> (u32, &str) {
    if let Some((number, suffix)) = id.split_once('-')
        && !number.starts_with('0')
        && !number.starts_with('+')
        && let Ok(value) = number.parse::<u32>()
        && value != NO_NUMBER
    {
        return (value, suffix);
    }
    (NO_NUMBER, id)
}

/// Removes the feed prefix: `gr:tec:H2133-24291` and `tec:s-x` lose it.
pub fn strip_prefix(id: &str) -> &str {
    let mut rest = id;
    if let Some((head, tail)) = rest.split_once(':')
        && head.len() == 2
        && head.starts_with('g')
    {
        rest = tail;
    }
    rest.strip_prefix("tec:").unwrap_or(rest)
}

impl Timetable {
    pub fn text(&self, index: u32) -> &str {
        self.strings.get(index)
    }

    pub fn find_route(&self, id: &str) -> Option<u32> {
        self.routes_by_id
            .binary_search_by(|&i| self.text(self.routes[i as usize].id).cmp(id))
            .ok()
            .map(|at| self.routes_by_id[at])
    }

    pub fn find_stop(&self, id: &str) -> Option<u32> {
        self.stops_by_id
            .binary_search_by(|&i| self.text(self.stops[i as usize].id).cmp(id))
            .ok()
            .map(|at| self.stops_by_id[at])
    }

    pub fn find_trip(&self, id: &str) -> Option<u32> {
        let (number, suffix) = split_trip_id(id);
        let suffix = self.suffixes.binary_search_by(|&s| self.text(s).cmp(suffix)).ok()? as u16;
        self.trips_by_id
            .binary_search_by(|&i| {
                let trip = &self.trips[i as usize];
                (trip.number, trip.suffix).cmp(&(number, suffix))
            })
            .ok()
            .map(|at| self.trips_by_id[at])
    }

    pub fn trip_id(&self, trip: u32) -> String {
        let trip = &self.trips[trip as usize];
        let suffix = self.text(self.suffixes[trip.suffix as usize]);
        if trip.number == NO_NUMBER {
            suffix.to_owned()
        } else {
            format!("{}-{suffix}", trip.number)
        }
    }

    pub fn pattern_of(&self, trip: u32) -> &Pattern {
        &self.patterns[self.trips[trip as usize].pattern as usize]
    }

    /// Scheduled arrival, seconds from the service day origin.
    pub fn arrival(&self, trip: u32, position: u32) -> u32 {
        let trip = &self.trips[trip as usize];
        trip.start + u32::from(self.arrivals[(trip.profile + position) as usize])
    }

    pub fn departure(&self, trip: u32, position: u32) -> u32 {
        let trip = &self.trips[trip as usize];
        trip.start + u32::from(self.departures[(trip.profile + position) as usize])
    }

    pub fn runs_on(&self, service: u16, day: Day) -> bool {
        let offset = day - self.base_day;
        if offset < 0 || offset >= self.day_count as i32 {
            return false;
        }
        let words = self.day_count.div_ceil(32) as usize;
        let word = service as usize * words + offset as usize / 32;
        self.service_bits.get(word).is_some_and(|w| w >> (offset % 32) & 1 == 1)
    }

    pub fn trip_runs_on(&self, trip: u32, day: Day) -> bool {
        self.runs_on(self.trips[trip as usize].service, day)
    }

    pub fn shape(&self, index: u32) -> Vec<Point5> {
        if index as usize >= self.shape_ends.len() {
            return Vec::new();
        }
        decode_shape(&self.shape_bytes[row(&self.shape_ends, index)])
    }

    pub fn platforms(&self, station: u32) -> &[u32] {
        &self.children[row(&self.children_ends, station)]
    }

    /// Patterns that serve a stop, with the position in each.
    pub fn stop_uses(&self, stop: u32) -> &[StopUse] {
        &self.uses[row(&self.uses_ends, stop)]
    }

    pub fn stop_transfers(&self, stop: u32) -> &[Transfer] {
        &self.transfers[row(&self.transfer_ends, stop)]
    }

    /// Distances of the stops along the shape, in metres.
    pub fn along(&self, pattern: &Pattern, position: u32) -> f64 {
        f64::from(self.pattern_along[(pattern.first_stop + position) as usize]) / 10.0
    }

    pub fn stop_at(&self, pattern: &Pattern, position: u32) -> u32 {
        self.pattern_stops[(pattern.first_stop + position) as usize]
    }

    /// Position of a GTFS `stop_sequence` in a pattern.
    pub fn position_of_sequence(&self, pattern: &Pattern, sequence: u32) -> Option<u32> {
        let sequence = u16::try_from(sequence).ok()?;
        self.pattern_sequences[pattern.stops()].binary_search(&sequence).ok().map(|p| p as u32)
    }

    /// Bytes held by the arrays, for the logs.
    pub fn memory(&self) -> usize {
        use std::mem::size_of_val;
        size_of_val(&self.strings.bytes[..])
            + size_of_val(&self.strings.ends[..])
            + size_of_val(&self.routes[..])
            + size_of_val(&self.stops[..])
            + size_of_val(&self.search_names.bytes[..])
            + size_of_val(&self.patterns[..])
            + size_of_val(&self.pattern_stops[..])
            + size_of_val(&self.pattern_sequences[..])
            + size_of_val(&self.pattern_rules[..])
            + size_of_val(&self.pattern_along[..])
            + size_of_val(&self.uses[..])
            + size_of_val(&self.trips[..])
            + size_of_val(&self.trips_by_id[..])
            + size_of_val(&self.arrivals[..])
            + size_of_val(&self.departures[..])
            + size_of_val(&self.shape_bytes[..])
            + size_of_val(&self.transfers[..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_are_removed() {
        assert_eq!(strip_prefix("gr:tec:H2133-24291"), "H2133-24291");
        assert_eq!(strip_prefix("tec:s-poulseureglise"), "s-poulseureglise");
        assert_eq!(strip_prefix("H2133-24291"), "H2133-24291");
    }

    #[test]
    fn trip_ids_split_without_loss() {
        assert_eq!(split_trip_id("58083581-H_2027-01"), (58_083_581, "H_2027-01"));
        assert_eq!(split_trip_id("0123-A"), (NO_NUMBER, "0123-A"));
        assert_eq!(split_trip_id("night"), (NO_NUMBER, "night"));
        assert_eq!(split_trip_id("99999999999-A"), (NO_NUMBER, "99999999999-A"));
    }
}
