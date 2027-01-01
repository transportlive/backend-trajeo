//! Trips and their times, grouped into patterns and profiles.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use bytemuck::{Pod, Zeroable};

use super::shapes::{RailShapes, Shapes};
use super::source::{Source, read_table, required};
use super::spill::Spill;
use super::{Import, Interner, Report, sorted_by_text};
use crate::core::geo::{Point5, Track, encode_shape};
use crate::core::time::parse_gtfs_time;
use crate::timetable::model::*;
use crate::timetable::naming::{TripIds, hash64, split_trip_id, wide};

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct RawTime {
    trip: u32,
    stop: u32,
    /// `NONE` when the feed leaves the time blank.
    arrival: u32,
    departure: u32,
    sequence: u16,
    rules: u16,
}

struct RawTrip {
    key: (u32, u32),
    route: u32,
    service: u32,
    shape: u32,
    headsign: u32,
    direction: u32,
}

/// What the other files gave, by id of the feed.
pub(super) struct Known {
    pub(super) routes: HashMap<String, u32>,
    pub(super) services: HashMap<String, u32>,
    pub(super) stops: HashMap<Vec<u8>, u32>,
    pub(super) shapes: Shapes,
}

/// Fills blank times by linear interpolation. The first and last must exist.
fn fill_blanks(times: &mut [RawTime]) -> Option<()> {
    for time in times.iter_mut() {
        if time.arrival == NONE {
            time.arrival = time.departure;
        }
        if time.departure == NONE {
            time.departure = time.arrival;
        }
    }
    if times.first()?.arrival == NONE || times.last()?.arrival == NONE {
        return None;
    }
    let mut known = 0;
    for i in 1..times.len() {
        if times[i].arrival == NONE {
            continue;
        }
        let gap = (i - known) as u32;
        let from = times[known].departure;
        let span = times[i].arrival.saturating_sub(from);
        for (step, time) in times[known + 1..i].iter_mut().enumerate() {
            time.arrival = from + span * (step as u32 + 1) / gap;
            time.departure = time.arrival;
        }
        known = i;
    }
    Some(())
}

/// The texts at the end of the ids, each kept once.
#[derive(Default)]
struct Suffixes {
    texts: Vec<String>,
    index: HashMap<String, u32>,
}

impl Suffixes {
    fn add(&mut self, text: &str) -> u32 {
        if let Some(&index) = self.index.get(text) {
            return index;
        }
        let index = self.texts.len() as u32;
        self.texts.push(text.to_owned());
        self.index.insert(text.to_owned(), index);
        index
    }

    /// Puts them in text order, so that an id can be found by binary search.
    /// Returns the new index of each.
    fn store(self, interner: &mut Interner, t: &mut Timetable) -> Vec<u32> {
        let order = sorted_by_text(self.texts.len(), |i| self.texts[i as usize].clone());
        let mut rank = vec![0; order.len()];
        for (new, &old) in order.iter().enumerate() {
            rank[old as usize] = new as u32;
            t.suffixes.push(interner.add(&self.texts[old as usize]));
        }
        rank
    }
}

type PatternKey = (u32, u32, u32, Vec<(u32, u16, u16)>);

pub(super) fn read_trips(
    source: &mut dyn Source,
    import: &Import,
    spill: Option<&Path>,
    known: Known,
    (interner, t, report): (&mut Interner, &mut Timetable, &mut Report),
) -> Result<()> {
    let mut suffixes = Suffixes::default();
    let mut raw_trips: Vec<RawTrip> = Vec::new();
    // By hash: the ids of some carriers are very long.
    let mut trip_index: HashMap<u64, u32> = HashMap::new();
    let columns =
        ["trip_id", "route_id", "service_id", "?shape_id", "?trip_headsign", "?direction_id"];
    let found = read_table((&mut *source, import.limits), "trips.txt", &columns, |row| {
        let (Some(&route), Some(&service)) =
            (known.routes.get(row.text(1)?), known.services.get(row.text(2)?))
        else {
            report.skipped_trips += 1;
            return Ok(());
        };
        let local = import.naming.local(row.text(0)?);
        let key = match import.naming.trip_ids {
            TripIds::Text => {
                let (number, suffix) = split_trip_id(local);
                (number, suffixes.add(suffix))
            }
            TripIds::Hashed => wide(hash64(local.as_bytes())),
            form => wide(form.parse(local).context("unexpected form of trip id")?),
        };
        let known_trip = trip_index.insert(hash64(row.bytes(0)), raw_trips.len() as u32);
        ensure!(known_trip.is_none(), "two trips share the same id");
        raw_trips.push(RawTrip {
            key,
            route,
            service,
            shape: known.shapes.get(row.bytes(3)).copied().unwrap_or(NONE),
            headsign: interner.add(&import.name(row.text(4)?)),
            direction: row.number(5).unwrap_or(0),
        });
        Ok(())
    })?;
    required(found, "trips.txt")?;

    // The rows of one trip are scattered in the file.
    let mut times = Spill::<RawTime>::new(spill, "times")?;
    let mut last_trip: (Vec<u8>, u32) = (Vec::new(), NONE);
    let columns = [
        "trip_id",
        "stop_id",
        "stop_sequence",
        "arrival_time",
        "departure_time",
        "?pickup_type",
        "?drop_off_type",
    ];
    let found = read_table((source, import.limits), "stop_times.txt", &columns, |row| {
        if last_trip.0 != row.bytes(0) {
            let index = trip_index.get(&hash64(row.bytes(0))).copied().unwrap_or(NONE);
            last_trip.0.clear();
            last_trip.0.extend_from_slice(row.bytes(0));
            last_trip.1 = index;
        }
        let Some(&stop) = known.stops.get(row.bytes(1)) else { return Ok(()) };
        if last_trip.1 == NONE {
            return Ok(());
        }
        let time = |column| -> Result<u32> {
            match row.bytes(column) {
                b"" => Ok(NONE),
                text => parse_gtfs_time(text).context("bad time"),
            }
        };
        let forbidden = |column, bit| if row.bytes(column) == b"1" { bit } else { 0 };
        let time = RawTime {
            trip: last_trip.1,
            stop,
            arrival: time(3)?,
            departure: time(4)?,
            sequence: row.number(2).context("bad stop_sequence")?,
            rules: u16::from(forbidden(5, NO_PICKUP) | forbidden(6, NO_DROP_OFF)),
        };
        report.stop_times += 1;
        times.push(time.trip, time)
    })?;
    required(found, "stop_times.txt")?;
    drop((trip_index, known));

    // Group identical stop lists and identical rhythms.
    let mut pattern_index: HashMap<PatternKey, u32> = HashMap::new();
    let mut profile_index: HashMap<Vec<(u16, u16)>, u32> = HashMap::new();
    let mut trips: Vec<Trip> = Vec::with_capacity(raw_trips.len());
    times.read(|mut times| {
        times.sort_unstable_by_key(|r| (r.trip, r.sequence));
        for group in times.chunk_by_mut(|a, b| a.trip == b.trip) {
            let raw = &raw_trips[group[0].trip as usize];
            let Some((start, profile)) = profile_of(group) else {
                report.skipped_trips += 1;
                continue;
            };
            let profile = *profile_index.entry(profile).or_insert_with_key(|profile| {
                let offset = t.arrivals.len() as u32;
                t.arrivals.extend(profile.iter().map(|p| p.0));
                t.departures.extend(profile.iter().map(|p| p.1));
                offset
            });
            let list = group.iter().map(|r| (r.stop, r.sequence, r.rules)).collect();
            let next = pattern_index.len() as u32;
            let pattern =
                *pattern_index.entry((raw.route, raw.direction, raw.shape, list)).or_insert(next);
            let (headsign, service) = (raw.headsign, raw.service);
            let (high, low) = raw.key;
            trips.push(Trip { high, low, start, profile, headsign, pattern, service });
        }
        Ok(())
    })?;
    drop(raw_trips);
    ensure!(!trips.is_empty(), "no usable trip");
    report.trips = trips.len();
    report.patterns = pattern_index.len();
    report.profiles = profile_index.len();
    drop(profile_index);

    add_patterns(pattern_index, import.tracks, t)?;
    if import.naming.trip_ids == TripIds::Text {
        let rank = suffixes.store(interner, t);
        trips.iter_mut().for_each(|trip| trip.low = rank[trip.low as usize]);
    }
    trips.sort_unstable_by_key(|trip| (trip.pattern, trip.start, trip.key()));
    for (index, trip) in trips.iter().enumerate() {
        let pattern = &mut t.patterns[trip.pattern as usize];
        if pattern.trip_count == 0 {
            pattern.first_trip = index as u32;
        }
        pattern.trip_count += 1;
    }
    t.trips = trips.into();
    let mut by_id: Vec<u32> = (0..t.trips.len() as u32).collect();
    by_id.sort_unstable_by_key(|&i| t.trips[i as usize].key());
    // Two different ids with the same hash would show up here.
    if by_id.windows(2).any(|w| t.trips[w[0] as usize].key() == t.trips[w[1] as usize].key()) {
        bail!("two trips share the same id");
    }
    t.trips_by_id = by_id.into();
    Ok(())
}

/// Start of a trip and its rhythm, or `None` when it cannot be used.
fn profile_of(times: &mut [RawTime]) -> Option<(u32, Vec<(u16, u16)>)> {
    if times.len() < 2 {
        return None;
    }
    fill_blanks(times)?;
    let start = times[0].arrival;
    let mut previous = 0u16;
    let profile = times.iter().map(|r| {
        // Times that go backwards are data errors: hold the last one.
        let arrival = u16::try_from(r.arrival.saturating_sub(start)).ok()?.max(previous);
        let departure = u16::try_from(r.departure.saturating_sub(start)).ok()?.max(arrival);
        previous = departure;
        Some((arrival, departure))
    });
    Some((start, profile.collect::<Option<_>>()?))
}

fn add_patterns(
    index: HashMap<PatternKey, u32>,
    tracks: Option<&[u8]>,
    t: &mut Timetable,
) -> Result<()> {
    let mut patterns: Vec<(PatternKey, u32)> = index.into_iter().collect();
    patterns.sort_unstable_by_key(|(_, index)| *index);
    let mut rails = tracks.map(|packed| RailShapes::new(packed, t)).transpose()?;
    for ((route, direction, shape, list), _) in &patterns {
        let first_stop = t.pattern_stops.len() as u32;
        let stops: Vec<Point5> = list.iter().map(|s| t.stops[s.0 as usize].point()).collect();
        let is_train = kind_bit(t.routes[*route as usize].kind) == TRAIN;
        let shape = match &mut rails {
            Some(rails) if *shape == NONE && is_train => rails.shape(&stops, t),
            _ => *shape,
        };
        let line = if shape == NONE { stops.clone() } else { t.shape(shape) };
        let along = Track::new(&line).project_in_order(&stops);
        t.pattern_along.extend(along.iter().map(|m| (m * 10.0).round() as u32));
        t.pattern_stops.extend(list.iter().map(|s| s.0));
        t.pattern_sequences.extend(list.iter().map(|s| s.1));
        t.pattern_rules.extend(list.iter().map(|s| s.2 as u8));
        t.patterns.push(Pattern {
            route: *route,
            shape,
            first_stop,
            stop_count: list.len() as u32,
            direction: *direction,
            ..Pattern::default()
        });
    }
    // Patterns without a shape get a straight line between their stops.
    let mut straight: HashMap<Vec<u8>, u32> = HashMap::new();
    for index in 0..t.patterns.len() {
        if t.patterns[index].shape != NONE {
            continue;
        }
        let pattern = t.patterns[index];
        let line: Vec<Point5> =
            pattern.stops().map(|i| t.stops[t.pattern_stops[i] as usize].point()).collect();
        let mut bytes = Vec::new();
        encode_shape(&line, &mut bytes);
        t.patterns[index].is_straight = 1;
        t.patterns[index].shape = *straight.entry(bytes).or_insert_with_key(|bytes| {
            t.shape_bytes.extend(bytes);
            t.shape_ends.push(t.shape_bytes.len() as u32);
            t.shape_ends.len() as u32 - 1
        });
    }
    Ok(())
}
