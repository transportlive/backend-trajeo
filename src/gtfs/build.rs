//! Turns a GTFS archive into a `Timetable`. Runs as a separate short process,
//! so its memory peak never reaches the server.

use std::cell::Cell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};

use super::model::*;
use super::search::normalize;
use crate::geo::{Point5, Track, distance, encode_shape, simplify};
use crate::time::{Day, iso_weekday, parse_gtfs_date, parse_gtfs_time};

const SIMPLIFY_METERS: f64 = 5.0;
/// Interchanges between stops farther apart are not useful on foot.
const TRANSFER_STRAIGHT_METERS: f64 = 350.0;
pub const WALK_DETOUR: f64 = 1.3;
const MAX_DAYS: i32 = 400;
/// Limits on an archive that was corrupted or made to harm. The largest file of
/// the operator has 500 MB and 5.6 million rows.
const MAX_FILE_BYTES: u64 = 1_000_000_000;
const MAX_ROWS: usize = 12_000_000;
/// A quote that is never closed would load the rest of the file as one row.
const MAX_ROW_BYTES: u64 = 4 << 20;

/// Where the text files come from: an archive, or strings in the tests.
pub trait Source {
    /// Calls `read` with the file, or returns `false` when it does not exist.
    fn open(
        &mut self,
        name: &str,
        read: &mut dyn FnMut(&mut dyn Read) -> Result<()>,
    ) -> Result<bool>;
}

pub struct ZipSource(zip::ZipArchive<BufReader<File>>);

impl ZipSource {
    pub fn new(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        Ok(Self(zip::ZipArchive::new(BufReader::new(file))?))
    }
}

impl Source for ZipSource {
    fn open(
        &mut self,
        name: &str,
        read: &mut dyn FnMut(&mut dyn Read) -> Result<()>,
    ) -> Result<bool> {
        match self.0.by_name(name) {
            Ok(mut file) => read(&mut file).map(|()| true),
            Err(zip::result::ZipError::FileNotFound) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}

impl Source for HashMap<&str, String> {
    fn open(
        &mut self,
        name: &str,
        read: &mut dyn FnMut(&mut dyn Read) -> Result<()>,
    ) -> Result<bool> {
        match self.get(name) {
            Some(text) => read(&mut text.as_bytes()).map(|()| true),
            None => Ok(false),
        }
    }
}

/// Stops with an error instead of reading without end.
struct Capped<'a> {
    input: &'a mut dyn Read,
    left: u64,
    /// Bytes read since the last complete row.
    row: &'a Cell<u64>,
}

impl Read for Capped<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.input.read(buffer)?;
        self.left = self.left.checked_sub(read as u64).ok_or_else(too_large)?;
        self.row.set(self.row.get() + read as u64);
        if self.row.get() > MAX_ROW_BYTES + buffer.len() as u64 {
            Err(too_large())
        } else {
            Ok(read)
        }
    }
}

fn too_large() -> std::io::Error {
    std::io::Error::other("larger than any plausible file")
}

/// A CSV row with columns found by header name: the feed does not follow the
/// usual column order.
struct Row<'a> {
    record: &'a csv::ByteRecord,
    columns: &'a [Option<usize>],
}

impl Row<'_> {
    fn bytes(&self, column: usize) -> &[u8] {
        self.columns[column].and_then(|i| self.record.get(i)).unwrap_or_default().trim_ascii()
    }

    fn text(&self, column: usize) -> Result<&str> {
        Ok(std::str::from_utf8(self.bytes(column))?)
    }

    fn number<T: std::str::FromStr>(&self, column: usize) -> Option<T> {
        std::str::from_utf8(self.bytes(column)).ok()?.parse().ok()
    }
}

/// `names` starting with `?` are optional columns.
fn read_table(
    source: &mut dyn Source,
    file: &str,
    names: &[&str],
    mut each: impl FnMut(Row) -> Result<()>,
) -> Result<bool> {
    source.open(file, &mut |input| {
        let row = Cell::new(0);
        let input = Capped { input, left: MAX_FILE_BYTES, row: &row };
        let mut reader =
            csv::ReaderBuilder::new().buffer_capacity(1 << 20).flexible(true).from_reader(input);
        let headers = reader.byte_headers()?.clone();
        let mut columns = Vec::with_capacity(names.len());
        for name in names {
            let wanted = name.trim_start_matches('?');
            let at = headers.iter().position(|h| {
                h.strip_prefix(b"\xef\xbb\xbf").unwrap_or(h).trim_ascii() == wanted.as_bytes()
            });
            ensure!(at.is_some() || name.starts_with('?'), "{file}: column {wanted} is missing");
            columns.push(at);
        }
        let mut record = csv::ByteRecord::new();
        let mut rows = 0;
        while reader.read_byte_record(&mut record)? {
            row.set(0);
            rows += 1;
            ensure!(rows <= MAX_ROWS, "{file}: too many rows");
            each(Row { record: &record, columns: &columns }).with_context(|| {
                format!("{file}, line {}", record.position().map_or(0, |p| p.line()))
            })?;
        }
        Ok(())
    })
}

fn required(found: bool, file: &str) -> Result<()> {
    ensure!(found, "{file} is missing");
    Ok(())
}

#[derive(Default)]
struct Interner {
    strings: Strings,
    index: HashMap<String, u32>,
}

impl Interner {
    fn add(&mut self, text: &str) -> u32 {
        if let Some(&index) = self.index.get(text) {
            return index;
        }
        let index = self.strings.push(text);
        self.index.insert(text.to_owned(), index);
        index
    }
}

#[derive(Clone, Copy)]
struct RawTime {
    trip: u32,
    stop: u32,
    /// `NONE` when the feed leaves the time blank.
    arrival: u32,
    departure: u32,
    sequence: u16,
    rules: u8,
}

struct RawTrip {
    id: String,
    route: u32,
    service: u16,
    shape: u32,
    headsign: u32,
    direction: u32,
}

#[derive(Debug, Default)]
pub struct Report {
    pub trips: usize,
    pub stop_times: usize,
    pub skipped_trips: usize,
    pub patterns: usize,
    pub profiles: usize,
    pub shape_points: usize,
    pub kept_points: usize,
}

struct Services {
    index: HashMap<String, u16>,
    bits: Vec<u32>,
    base_day: Day,
    day_count: u32,
    last_day: Day,
}

fn read_services(source: &mut dyn Source, feed_end: Option<Day>) -> Result<Services> {
    struct Rule {
        id: String,
        start: Day,
        end: Day,
        weekdays: [bool; 7],
    }
    let mut rules = Vec::new();
    let columns = [
        "service_id",
        "start_date",
        "end_date",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    let has_calendar = read_table(source, "calendar.txt", &columns, |row| {
        let mut weekdays = [false; 7];
        for (i, day) in weekdays.iter_mut().enumerate() {
            *day = row.bytes(3 + i) == b"1";
        }
        rules.push(Rule {
            id: row.text(0)?.to_owned(),
            start: parse_gtfs_date(row.text(1)?).context("bad start_date")?,
            end: parse_gtfs_date(row.text(2)?).context("bad end_date")?,
            weekdays,
        });
        Ok(())
    })?;
    let mut exceptions: Vec<(String, Day, bool)> = Vec::new();
    let columns = ["service_id", "date", "exception_type"];
    let has_dates = read_table(source, "calendar_dates.txt", &columns, |row| {
        let day = parse_gtfs_date(row.text(1)?).context("bad date")?;
        exceptions.push((row.text(0)?.to_owned(), day, row.bytes(2) == b"1"));
        Ok(())
    })?;
    ensure!(has_calendar || has_dates, "no calendar");

    let first = rules.iter().map(|r| r.start).chain(exceptions.iter().map(|e| e.1)).min();
    let last = rules.iter().map(|r| r.end).chain(exceptions.iter().map(|e| e.1)).max();
    let (base_day, last) = (first.context("empty calendar")?, last.context("empty calendar")?);
    // Some calendars run past the end of the feed: only the feed date is reliable.
    let last_day = feed_end.map_or(last, |end| last.min(end)).min(base_day + MAX_DAYS);
    ensure!(last_day >= base_day, "the feed is over before it starts");
    let day_count = (last_day - base_day + 1) as u32;
    let words = day_count.div_ceil(32) as usize;

    let mut index = HashMap::new();
    let mut bits: Vec<u32> = Vec::new();
    let mut slot = |id: &str, bits: &mut Vec<u32>| -> Result<usize> {
        if let Some(&i) = index.get(id) {
            return Ok(usize::from(i));
        }
        let next = u16::try_from(index.len()).context("too many services")?;
        index.insert(id.to_owned(), next);
        bits.resize(bits.len() + words, 0);
        Ok(usize::from(next))
    };
    for rule in &rules {
        let service = slot(&rule.id, &mut bits)?;
        for day in rule.start.max(base_day)..=rule.end.min(last_day) {
            if rule.weekdays[usize::from(iso_weekday(day)) - 1] {
                let offset = (day - base_day) as usize;
                bits[service * words + offset / 32] |= 1 << (offset % 32);
            }
        }
    }
    // Exceptions override the weekly rules, whatever the file order.
    for (id, day, added) in &exceptions {
        let service = slot(id, &mut bits)?;
        if (base_day..=last_day).contains(day) {
            let offset = (day - base_day) as usize;
            let word = &mut bits[service * words + offset / 32];
            if *added { *word |= 1 << (offset % 32) } else { *word &= !(1 << (offset % 32)) }
        }
    }
    Ok(Services { index, bits, base_day, day_count, last_day })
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

fn hex_color(row: &Row, column: usize, default: u32) -> u32 {
    std::str::from_utf8(row.bytes(column))
        .ok()
        .filter(|t| t.len() == 6)
        .and_then(|t| u32::from_str_radix(t, 16).ok())
        .unwrap_or(default)
}

fn sorted_by_text(count: usize, text: impl Fn(u32) -> String) -> Vec<u32> {
    let mut order: Vec<u32> = (0..count as u32).collect();
    order.sort_by_cached_key(|&i| text(i));
    order
}

pub fn build(source: &mut dyn Source) -> Result<(Timetable, Report)> {
    let mut report = Report::default();
    let mut interner = Interner::default();
    let mut t = Timetable::default();

    // Feed description.
    let mut feed_end = None;
    let mut feed_version = String::new();
    let columns = ["?feed_version", "?feed_end_date", "?feed_start_date"];
    read_table(source, "feed_info.txt", &columns, |row| {
        feed_version = row.text(0)?.to_owned();
        feed_end = parse_gtfs_date(row.text(1)?);
        t.dataset_day =
            parse_gtfs_date(&feed_version).or(parse_gtfs_date(row.text(2)?)).unwrap_or_default();
        Ok(())
    })?;
    let services = read_services(source, feed_end)?;
    (t.base_day, t.day_count, t.last_day) =
        (services.base_day, services.day_count, services.last_day);
    if t.dataset_day == 0 {
        t.dataset_day = t.base_day;
    }

    // Routes.
    let mut route_index: HashMap<String, u32> = HashMap::new();
    let columns = [
        "route_id",
        "?route_short_name",
        "?route_long_name",
        "?route_color",
        "?route_text_color",
        "route_type",
    ];
    let found = read_table(source, "routes.txt", &columns, |row| {
        route_index.insert(row.text(0)?.to_owned(), t.routes.len() as u32);
        t.routes.push(Route {
            id: interner.add(strip_prefix(row.text(0)?)),
            short_name: interner.add(row.text(1)?),
            long_name: interner.add(row.text(2)?),
            color: hex_color(&row, 3, 0xFF_FF_FF),
            text_color: hex_color(&row, 4, 0),
            kind: row.number(5).unwrap_or(3),
        });
        Ok(())
    })?;
    required(found, "routes.txt")?;
    ensure!(t.routes.len() < usize::from(u16::MAX), "too many routes for the live frame format");

    // Stops.
    let mut stop_index: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut parents: Vec<Vec<u8>> = Vec::new();
    let columns = [
        "stop_id",
        "?stop_name",
        "stop_lat",
        "stop_lon",
        "?location_type",
        "?parent_station",
        "?wheelchair_boarding",
        "?platform_code",
    ];
    let found = read_table(source, "stops.txt", &columns, |row| {
        // Entrances and boarding areas are of no use here.
        let location: u8 = row.number(4).unwrap_or(0);
        let (Some(lat), Some(lon)) = (row.number::<f64>(2), row.number::<f64>(3)) else {
            return Ok(());
        };
        if location > 1 {
            return Ok(());
        }
        stop_index.insert(row.bytes(0).to_vec(), t.stops.len() as u32);
        parents.push(row.bytes(5).to_vec());
        let name = row.text(1)?;
        t.search_names.push(&normalize(name));
        t.stops.push(Stop {
            id: interner.add(strip_prefix(row.text(0)?)),
            name: interner.add(name),
            platform: interner.add(row.text(7)?),
            parent: NONE,
            lat: (lat * 1e6).round() as i32,
            lon: (lon * 1e6).round() as i32,
            is_station: u16::from(location == 1),
            wheelchair: row.number(6).unwrap_or(0),
        });
        Ok(())
    })?;
    required(found, "stops.txt")?;
    let mut children = vec![Vec::new(); t.stops.len()];
    for (index, parent) in parents.iter().enumerate() {
        if let Some(&parent) = stop_index.get(parent) {
            t.stops[index].parent = parent;
            children[parent as usize].push(index as u32);
        }
    }
    for list in children {
        t.children.extend(list);
        t.children_ends.push(t.children.len() as u32);
    }

    // Shapes: rows are neither sorted nor contiguous.
    let mut shape_index: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut points: Vec<(u32, u32, Point5)> = Vec::new();
    let mut last_shape: (Vec<u8>, u32) = (Vec::new(), NONE);
    let columns = ["shape_id", "shape_pt_sequence", "shape_pt_lat", "shape_pt_lon"];
    read_table(source, "shapes.txt", &columns, |row| {
        let id = row.bytes(0);
        if last_shape.1 == NONE || last_shape.0 != id {
            let next = shape_index.len() as u32;
            last_shape = (id.to_vec(), *shape_index.entry(id.to_vec()).or_insert(next));
        }
        let point = Point5::from_degrees(
            row.number(2).context("bad latitude")?,
            row.number(3).context("bad longitude")?,
        );
        points.push((last_shape.1, row.number(1).context("bad sequence")?, point));
        Ok(())
    })?;
    points.sort_unstable_by_key(|&(shape, sequence, _)| (shape, sequence));
    report.shape_points = points.len();
    let mut stored: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut shape_of: Vec<u32> = Vec::with_capacity(shape_index.len());
    for group in points.chunk_by(|a, b| a.0 == b.0) {
        let line: Vec<Point5> = group.iter().map(|p| p.2).collect();
        let kept = simplify(&line, SIMPLIFY_METERS);
        let mut bytes = Vec::new();
        encode_shape(&kept, &mut bytes);
        let next = stored.len() as u32;
        let slot = *stored.entry(bytes).or_insert_with_key(|bytes| {
            t.shape_bytes.extend_from_slice(bytes);
            t.shape_ends.push(t.shape_bytes.len() as u32);
            report.kept_points += kept.len();
            next
        });
        shape_of.push(slot);
    }
    drop((points, stored));

    // Trips.
    let mut raw_trips: Vec<RawTrip> = Vec::new();
    let mut trip_index: HashMap<Vec<u8>, u32> = HashMap::new();
    let columns =
        ["trip_id", "route_id", "service_id", "?shape_id", "?trip_headsign", "?direction_id"];
    let found = read_table(source, "trips.txt", &columns, |row| {
        let (Some(&route), Some(&service)) =
            (route_index.get(row.text(1)?), services.index.get(row.text(2)?))
        else {
            report.skipped_trips += 1;
            return Ok(());
        };
        trip_index.insert(row.bytes(0).to_vec(), raw_trips.len() as u32);
        raw_trips.push(RawTrip {
            id: strip_prefix(row.text(0)?).to_owned(),
            route,
            service,
            shape: shape_index.get(row.bytes(3)).map_or(NONE, |&s| shape_of[s as usize]),
            headsign: interner.add(row.text(4)?),
            direction: row.number(5).unwrap_or(0),
        });
        Ok(())
    })?;
    required(found, "trips.txt")?;

    // Stop times: the rows of one trip are scattered in the file.
    let mut times: Vec<RawTime> = Vec::new();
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
    let found = read_table(source, "stop_times.txt", &columns, |row| {
        if last_trip.0 != row.bytes(0) {
            last_trip =
                (row.bytes(0).to_vec(), trip_index.get(row.bytes(0)).copied().unwrap_or(NONE));
        }
        let Some(&stop) = stop_index.get(row.bytes(1)) else { return Ok(()) };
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
        times.push(RawTime {
            trip: last_trip.1,
            stop,
            arrival: time(3)?,
            departure: time(4)?,
            sequence: row.number(2).context("bad stop_sequence")?,
            rules: forbidden(5, NO_PICKUP) | forbidden(6, NO_DROP_OFF),
        });
        Ok(())
    })?;
    required(found, "stop_times.txt")?;
    drop((trip_index, stop_index));
    times.sort_unstable_by_key(|r| (r.trip, r.sequence));
    report.stop_times = times.len();

    // Group identical stop lists and identical rhythms.
    type PatternKey = (u32, u32, u32, Vec<(u32, u16, u8)>);
    let mut pattern_index: HashMap<PatternKey, u32> = HashMap::new();
    let mut profile_index: HashMap<Vec<(u16, u16)>, u32> = HashMap::new();
    let mut trips: Vec<(Trip, u32)> = Vec::with_capacity(raw_trips.len());
    let mut suffix_index: HashMap<String, u16> = HashMap::new();
    let mut suffix_texts: Vec<String> = Vec::new();
    for group in times.chunk_by_mut(|a, b| a.trip == b.trip) {
        let raw = &raw_trips[group[0].trip as usize];
        if group.len() < 2 || fill_blanks(group).is_none() {
            report.skipped_trips += 1;
            continue;
        }
        let start = group[0].arrival;
        let mut previous = 0u16;
        let profile: Option<Vec<(u16, u16)>> = group
            .iter()
            .map(|r| {
                // Times that go backwards are data errors: hold the last one.
                let arrival = u16::try_from(r.arrival.saturating_sub(start)).ok()?.max(previous);
                let departure = u16::try_from(r.departure.saturating_sub(start)).ok()?.max(arrival);
                previous = departure;
                Some((arrival, departure))
            })
            .collect();
        let Some(profile) = profile else {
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
        let (number, suffix) = split_trip_id(&raw.id);
        let suffix = match suffix_index.get(suffix) {
            Some(&s) => s,
            None => {
                let next =
                    u16::try_from(suffix_texts.len()).context("too many trip id suffixes")?;
                suffix_index.insert(suffix.to_owned(), next);
                suffix_texts.push(suffix.to_owned());
                next
            }
        };
        let trip = Trip {
            number,
            start,
            profile,
            headsign: raw.headsign,
            pattern,
            suffix,
            service: raw.service,
        };
        trips.push((trip, pattern));
    }
    drop((times, raw_trips));
    ensure!(!trips.is_empty(), "no usable trip");
    report.trips = trips.len();
    report.patterns = pattern_index.len();
    report.profiles = profile_index.len();

    // Suffixes in text order, so that an id can be found by binary search.
    let order = sorted_by_text(suffix_texts.len(), |i| suffix_texts[i as usize].clone());
    let mut rank = vec![0u16; order.len()];
    for (new, &old) in order.iter().enumerate() {
        rank[old as usize] = new as u16;
        t.suffixes.push(interner.add(&suffix_texts[old as usize]));
    }

    // Patterns.
    let mut patterns: Vec<(PatternKey, u32)> = pattern_index.into_iter().collect();
    patterns.sort_unstable_by_key(|(_, index)| *index);
    for ((route, direction, shape, list), _) in &patterns {
        let first_stop = t.pattern_stops.len() as u32;
        let stops: Vec<Point5> = list.iter().map(|s| t.stops[s.0 as usize].point()).collect();
        let line = match *shape {
            NONE => stops.clone(),
            index => t.shape(index),
        };
        let along = Track::new(&line).project_in_order(&stops);
        t.pattern_along.extend(along.iter().map(|m| (m * 10.0).round() as u32));
        t.pattern_stops.extend(list.iter().map(|s| s.0));
        t.pattern_sequences.extend(list.iter().map(|s| s.1));
        t.pattern_rules.extend(list.iter().map(|s| s.2));
        t.patterns.push(Pattern {
            route: *route,
            shape: *shape,
            first_stop,
            stop_count: list.len() as u32,
            direction: *direction,
            ..Pattern::default()
        });
    }
    // Patterns without a shape get a straight line between their stops.
    for index in 0..t.patterns.len() {
        if t.patterns[index].shape == NONE {
            let pattern = t.patterns[index];
            let line: Vec<Point5> =
                pattern.stops().map(|i| t.stops[t.pattern_stops[i] as usize].point()).collect();
            encode_shape(&line, &mut t.shape_bytes);
            t.shape_ends.push(t.shape_bytes.len() as u32);
            t.patterns[index].shape = t.shape_ends.len() as u32 - 1;
        }
    }

    trips.sort_unstable_by_key(|(trip, pattern)| (*pattern, trip.start, trip.number, trip.suffix));
    for (index, (mut trip, pattern)) in trips.into_iter().enumerate() {
        trip.suffix = rank[usize::from(trip.suffix)];
        let pattern = &mut t.patterns[pattern as usize];
        if pattern.trip_count == 0 {
            pattern.first_trip = index as u32;
        }
        pattern.trip_count += 1;
        t.trips.push(trip);
    }
    let mut by_id: Vec<u32> = (0..t.trips.len() as u32).collect();
    by_id.sort_unstable_by_key(|&i| (t.trips[i as usize].number, t.trips[i as usize].suffix));
    let id_of = |i: u32| (t.trips[i as usize].number, t.trips[i as usize].suffix);
    if by_id.windows(2).any(|w| id_of(w[0]) == id_of(w[1])) {
        bail!("two trips share the same id");
    }
    t.trips_by_id = by_id;

    let mut uses = vec![Vec::new(); t.stops.len()];
    for (index, pattern) in t.patterns.iter().enumerate() {
        for (position, i) in pattern.stops().enumerate() {
            uses[t.pattern_stops[i] as usize]
                .push(StopUse { pattern: index as u32, position: position as u32 });
        }
    }
    for list in &uses {
        t.uses.extend(list);
        t.uses_ends.push(t.uses.len() as u32);
    }
    build_transfers(&mut t, &uses);

    t.service_bits = services.bits;
    t.strings = interner.strings;
    let route_text = |i: u32| t.strings.get(t.routes[i as usize].id).to_owned();
    t.routes_by_id = sorted_by_text(t.routes.len(), route_text);
    let stop_text = |i: u32| t.strings.get(t.stops[i as usize].id).to_owned();
    t.stops_by_id = sorted_by_text(t.stops.len(), stop_text);
    t.version = version_of(&t, &feed_version);
    Ok((t, report))
}

fn version_of(t: &Timetable, feed_version: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(&t.strings.bytes);
    hash.update(bytemuck::cast_slice::<_, u8>(&t.routes));
    hash.update(bytemuck::cast_slice::<_, u8>(&t.trips));
    hash.update(bytemuck::cast_slice::<_, u8>(&t.service_bits));
    let digest = hash.finalize();
    let label: String =
        feed_version.chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect();
    format!("{label}-{:02x}{:02x}{:02x}{:02x}", digest[0], digest[1], digest[2], digest[3])
}

/// Walking links between nearby stops that are served by at least one line.
fn build_transfers(t: &mut Timetable, uses: &[Vec<StopUse>]) {
    let mut served: Vec<u32> =
        (0..t.stops.len() as u32).filter(|&i| !uses[i as usize].is_empty()).collect();
    served.sort_unstable_by_key(|&i| t.stops[i as usize].lat);
    let reach = (TRANSFER_STRAIGHT_METERS / 111_195.0 * 1e6) as i32 + 1;
    let mut links: Vec<Vec<Transfer>> = vec![Vec::new(); t.stops.len()];
    for (at, &from) in served.iter().enumerate() {
        let a = t.stops[from as usize];
        for &to in &served[at + 1..] {
            let b = t.stops[to as usize];
            if b.lat - a.lat > reach {
                break;
            }
            let straight = distance(a.lat(), a.lon(), b.lat(), b.lon());
            if straight <= TRANSFER_STRAIGHT_METERS {
                let meters = (straight * WALK_DETOUR).round() as u32;
                links[from as usize].push(Transfer { to, meters });
                links[to as usize].push(Transfer { to: from, meters });
            }
        }
    }
    for list in links {
        t.transfers.extend(list);
        t.transfer_ends.push(t.transfers.len() as u32);
    }
}
