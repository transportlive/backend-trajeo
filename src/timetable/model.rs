//! Compact timetable. Flat arrays with offsets, no allocation per object.
//!
//! A *pattern* is a unique (route, direction, shape, stop list, rules). Its trips
//! are stored together, sorted by start time. A trip points to a *profile*:
//! arrival and departure offsets shared by all trips with the same rhythm.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::OnceLock;

use bytemuck::{Pod, Zeroable};

use super::array::Array;
use super::naming::{TripIds, split_trip_id, wide};
use crate::core::geo::{Point5, decode_shape};
use crate::core::time::Day;

pub const NONE: u32 = u32::MAX;

#[derive(Default)]
pub struct Strings {
    pub bytes: Array<u8>,
    /// End offset of each string; the start is the previous end.
    pub ends: Array<u32>,
}

impl Strings {
    pub fn get(&self, index: u32) -> &str {
        let index = index as usize;
        let Some(&end) = self.ends.get(index) else { return "" };
        let start = if index == 0 { 0 } else { self.ends[index - 1] };
        std::str::from_utf8(&self.bytes[start as usize..end as usize]).unwrap_or("")
    }

    pub fn push(&mut self, text: &str) -> u32 {
        self.bytes.extend(text.as_bytes());
        self.ends.push(self.bytes.len() as u32);
        self.ends.len() as u32 - 1
    }

    /// Adds all the strings of another list. Their indexes grow by the result.
    pub fn append(&mut self, other: &Self) -> u32 {
        let (first, offset) = (self.ends.len() as u32, self.bytes.len() as u32);
        self.bytes.extend(&other.bytes);
        self.ends.extend(other.ends.iter().map(|end| end + offset));
        first
    }
}

/// What one carrier brought to the network. A timetable just built from an
/// archive has one part.
#[derive(Clone, Copy, Debug, Pod, Zeroable, Default)]
#[repr(C)]
pub struct Part {
    /// Id of the carrier, which begins the ids of its objects.
    pub id: u32,
    pub version: u32,
    pub dataset_day: Day,
    pub last_day: Day,
    /// How its trips are named, see `TripIds`.
    pub trip_ids: u32,
    pub first_route: u32,
    pub route_count: u32,
    pub first_trip: u32,
    pub trip_count: u32,
    pub first_suffix: u32,
    pub suffix_count: u32,
}

#[derive(Clone, Copy, Pod, Zeroable, Default)]
#[repr(C)]
pub struct Route {
    pub id: u32,
    pub short_name: u32,
    pub long_name: u32,
    pub color: u32,
    pub text_color: u32,
    /// GTFS route type.
    pub kind: u32,
    /// Index in `parts`.
    pub part: u32,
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
    /// Index in `parts`.
    pub part: u16,
    /// Shortest time to change at this stop, seconds; 0 = not published.
    pub change: u16,
    pub is_station: u8,
    pub wheelchair: u8,
    /// Kinds of vehicles that serve it, see `kind_bit`.
    pub kinds: u8,
    pub unused: u8,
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
    /// 1 = the operator publishes no shape: straight lines stand for it.
    pub is_straight: u32,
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
    /// The id, in the form that `Part::trip_ids` tells: a number and the index of
    /// a suffix in `suffixes`, or the two halves of 64 bits.
    pub high: u32,
    pub low: u32,
    /// Seconds from the service day origin to the first arrival.
    pub start: u32,
    /// Offset of the profile in `arrivals` and `departures`.
    pub profile: u32,
    pub headsign: u32,
    pub pattern: u32,
    pub service: u32,
}

impl Trip {
    pub fn key(&self) -> (u32, u32) {
        (self.high, self.low)
    }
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

pub const BUS: u8 = 1;
pub const TRAM: u8 = 2;
pub const METRO: u8 = 4;
pub const TRAIN: u8 = 8;

/// The kind of vehicle of a GTFS route type, as a bit.
pub fn kind_bit(route_type: u32) -> u8 {
    match route_type {
        0 | 900..=999 => TRAM,
        1 | 400..=499 => METRO,
        2 | 100..=199 => TRAIN,
        _ => BUS,
    }
}

/// The languages of the names, in the order of `NameIn::language`.
pub const LANGUAGES: [&str; 4] = ["fr", "nl", "de", "en"];

/// A name in another language: both are indexes of texts.
#[derive(Clone, Copy, Pod, Zeroable, Default)]
#[repr(C)]
pub struct NameIn {
    pub language: u32,
    pub from: u32,
    pub to: u32,
}

#[derive(Default)]
pub struct Timetable {
    pub strings: Strings,
    pub parts: Array<Part>,
    /// Changes whenever the content changes; validity token for route indexes.
    pub version: String,
    /// First day covered by `service_bits`, and number of days.
    pub base_day: Day,
    pub day_count: u32,
    pub last_day: Day,

    pub routes: Array<Route>,
    /// Route indexes sorted by id.
    pub routes_by_id: Array<u32>,
    pub stops: Array<Stop>,
    pub stops_by_id: Array<u32>,
    /// Platforms of each station.
    pub children_ends: Array<u32>,
    pub children: Array<u32>,
    /// Accent-free lower-case names, same index as `stops`: one line for each
    /// language in which the name differs.
    pub search_names: Strings,
    /// Only the names that differ in the language.
    pub names: Array<NameIn>,
    /// Not in the file; see `importance`.
    pub importance: OnceLock<Vec<(u8, u8)>>,

    pub patterns: Array<Pattern>,
    pub pattern_stops: Array<u32>,
    pub pattern_sequences: Array<u16>,
    pub pattern_rules: Array<u8>,
    /// Distance along the simplified shape, decimetres.
    pub pattern_along: Array<u32>,
    pub uses_ends: Array<u32>,
    pub uses: Array<StopUse>,

    pub trips: Array<Trip>,
    /// Trip indexes, sorted by key inside each part.
    pub trips_by_id: Array<u32>,
    /// Sorted by text inside each part.
    pub suffixes: Array<u32>,
    pub arrivals: Array<u16>,
    pub departures: Array<u16>,
    pub service_bits: Array<u32>,

    pub shape_ends: Array<u32>,
    pub shape_bytes: Array<u8>,
    pub transfer_ends: Array<u32>,
    pub transfers: Array<Transfer>,
}

fn row(ends: &[u32], index: u32) -> Range<usize> {
    let index = index as usize;
    let start = if index == 0 { 0 } else { ends[index - 1] };
    start as usize..ends[index] as usize
}

impl Timetable {
    pub fn text(&self, index: u32) -> &str {
        self.strings.get(index)
    }

    /// What the carriers call this place in another language, if they say it.
    pub fn name_in(&self, language: &str, name: &str) -> Option<&str> {
        let code = LANGUAGES.iter().position(|l| *l == language)?;
        let mut names = self.names.iter().filter(|n| n.language as usize == code);
        names.find(|n| self.text(n.from) == name).map(|n| self.text(n.to))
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

    /// Id of a route, unless it is `NONE`.
    pub fn route_id(&self, route: u32) -> Option<String> {
        self.routes.get(route as usize).map(|r| self.text(r.id).to_owned())
    }

    /// Route indexes of the ids, `None` for an empty list. Unknown ids simply
    /// match nothing.
    pub fn route_set(&self, ids: &[String]) -> Option<HashSet<u32>> {
        (!ids.is_empty()).then(|| ids.iter().filter_map(|id| self.find_route(id)).collect())
    }

    /// Smaller = more likely to be the one meant by the name of a town; see `rank`.
    /// Computed once for all, some tens of milliseconds at the first call.
    pub fn importance(&self, stop: u32) -> (u8, u8) {
        let all = || (0..self.stops.len() as u32).map(|s| self.rank(s)).collect();
        self.importance.get_or_init(all)[stop as usize]
    }

    /// A railway station, then the metro, then the others. For equal kinds, where
    /// most vehicles call, there and within walking distance: the main station of a
    /// town is where the other lines meet.
    fn rank(&self, stop: u32) -> (u8, u8) {
        if self.stops[stop as usize].parent != NONE {
            return (u8::MAX, u8::MAX);
        }
        let kinds = self.stops[stop as usize].kinds;
        let class = match kinds {
            _ if kinds & TRAIN != 0 => 0,
            _ if kinds & METRO != 0 => 1,
            _ => 2,
        };
        let mut around = self.boarding(stop);
        let links = around.iter().flat_map(|&p| self.stop_transfers(p)).map(|l| l.to);
        around.extend(links.collect::<Vec<_>>());
        around.sort_unstable();
        around.dedup();
        let uses = around.into_iter().flat_map(|p| self.stop_uses(p));
        let trips: u32 = uses.map(|u| self.patterns[u.pattern as usize].trip_count).sum();
        // Powers of two: a small difference must not outweigh the name.
        (class, trips.leading_zeros() as u8)
    }

    /// The platforms behind a stop: those of a station, or the stop itself.
    pub fn boarding(&self, stop: u32) -> Vec<u32> {
        match self.platforms(stop) {
            [] => vec![stop],
            list => list.to_vec(),
        }
    }

    pub fn find_trip(&self, id: &str) -> Option<u32> {
        let (carrier, local) = id.split_once(':')?;
        let part = self.parts.iter().find(|p| self.text(p.id) == carrier)?;
        let key = match TripIds::from(part.trip_ids) {
            TripIds::Text => {
                let (number, suffix) = split_trip_id(local);
                let range = part.first_suffix..part.first_suffix + part.suffix_count;
                let suffixes = &self.suffixes[range.start as usize..range.end as usize];
                let at = suffixes.binary_search_by(|&s| self.text(s).cmp(suffix)).ok()?;
                (number, range.start + at as u32)
            }
            form => wide(form.parse(local)?),
        };
        let range = part.first_trip as usize..(part.first_trip + part.trip_count) as usize;
        let ids = &self.trips_by_id[range];
        let at = ids.binary_search_by_key(&key, |&i| self.trips[i as usize].key()).ok()?;
        Some(ids[at])
    }

    pub fn trip_id(&self, trip: u32) -> String {
        let part = &self.parts[self.route_of(trip).part as usize];
        let trip = &self.trips[trip as usize];
        let carrier = self.text(part.id);
        match TripIds::from(part.trip_ids) {
            TripIds::Text => {
                let suffix = self.text(self.suffixes[trip.low as usize]);
                match trip.high {
                    NONE => format!("{carrier}:{suffix}"),
                    number => format!("{carrier}:{number}-{suffix}"),
                }
            }
            form => {
                let value = u64::from(trip.high) << 32 | u64::from(trip.low);
                format!("{carrier}:{}", form.write(value))
            }
        }
    }

    pub fn route_of(&self, trip: u32) -> &Route {
        &self.routes[self.pattern_of(trip).route as usize]
    }

    /// Id of the carrier of a route.
    pub fn carrier_of(&self, route: &Route) -> &str {
        self.text(self.parts[route.part as usize].id)
    }

    pub fn part(&self, carrier: &str) -> Option<&Part> {
        self.parts.iter().find(|p| self.text(p.id) == carrier)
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

    pub fn runs_on(&self, service: u32, day: Day) -> bool {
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

    /// The line on the map, when the operator publishes it.
    pub fn published_shape(&self, pattern: &Pattern) -> Option<Vec<Point5>> {
        (pattern.is_straight == 0).then(|| self.shape(pattern.shape))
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
            + size_of_val(&self.names[..])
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
            + size_of_val(&self.service_bits[..])
    }
}
