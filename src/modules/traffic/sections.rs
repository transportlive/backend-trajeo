//! The road sections, made from the lines on the map: no road database is used.
//!
//! The shapes are walked one after the other, the busiest first. Where a shape
//! runs along known sections in the same direction it uses them; elsewhere it
//! makes new ones, cut at its stops. Lines that share a street therefore share
//! its sections, whatever their stops.

use std::collections::{BTreeMap, HashMap};

use super::frequency;
use crate::core::geo::{
    BBox, METERS_PER_DEGREE, Point5, Track, decode_shape, encode_shape, slice_shape,
};
use crate::timetable::Timetable;
use crate::timetable::model::{BUS, NONE, kind_bit};

/// Metres between two marks on a section.
const STEP: f64 = 25.0;
/// A shape follows a section when it passes this near its marks. Shapes are
/// simplified by 5 m, and two marks may be half a step apart.
const NEAR_METERS: f64 = 20.0;
const NEAR_DEGREES: i32 = 40;
/// A new section is at least and at most this long, but for the ends of a street.
const SHORTEST: f64 = 200.0;
const LONGEST: f64 = 500.0;
/// Shorter pieces of a shape are left without a section.
const LEAST: f64 = 75.0;
/// Unit of the distances of a `Span`, metres.
const UNIT: f64 = 2.0;
/// East-west size of a degree in Belgium, for one of latitude.
const FLATTENING: f64 = 0.64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    /// Middle of the section, which identifies it from one timetable to the next.
    pub middle: Point5,
    /// Degrees.
    pub heading: u16,
    /// Metres.
    pub length: u16,
    /// Stops at its ends or just beyond, or `NONE`.
    pub from: u32,
    pub to: u32,
}

/// Part of a shape that runs along a section.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub section: u32,
    start: u16,
    end: u16,
}

impl Span {
    fn new(section: u32, start: f64, end: f64) -> Self {
        // 131 km is more than any bus line: beyond, nothing is measured.
        Self { section, start: (start / UNIT) as u16, end: (end / UNIT) as u16 }
    }

    /// Metres from the beginning of the shape.
    pub fn start(&self) -> f64 {
        f64::from(self.start) * UNIT
    }

    pub fn end(&self) -> f64 {
        f64::from(self.end) * UNIT
    }
}

#[derive(Default)]
pub struct Sections {
    pub list: Vec<Section>,
    line_ends: Vec<u32>,
    line_bytes: Vec<u8>,
    /// By shape of the timetable.
    span_ends: Vec<u32>,
    spans: Vec<Span>,
    /// Metres of all the streets with a bus, those left out included, by tile.
    /// Sorted by tile.
    network: Vec<((i16, i16), u32)>,
}

/// Side of a tile, in degrees x 1e5.
const TILE: i32 = 2_000;

fn tile(point: Point5) -> (i16, i16) {
    (point.lat.div_euclid(TILE) as i16, point.lon.div_euclid(TILE) as i16)
}

/// A place on a known section.
struct Mark {
    x: f32,
    y: f32,
    section: u32,
    next: u32,
    heading: u16,
}

/// Marks by square of the ground.
#[derive(Default)]
struct Grid {
    first: HashMap<(i16, i16), u32>,
    marks: Vec<Mark>,
}

fn meters(point: Point5) -> (f64, f64) {
    let scale = METERS_PER_DEGREE / 1e5;
    (f64::from(point.lon) * scale * FLATTENING, f64::from(point.lat) * scale)
}

fn square(x: f64, y: f64) -> (i32, i32) {
    let size = NEAR_METERS * 2.0;
    ((x / size).floor() as i32, (y / size).floor() as i32)
}

/// Far places may share a key: the distance decides.
fn key(square: (i32, i32)) -> (i16, i16) {
    (square.0 as i16, square.1 as i16)
}

pub fn turn_between(a: u16, b: u16) -> i32 {
    let turn = (i32::from(a) - i32::from(b)).rem_euclid(360);
    turn.min(360 - turn)
}

impl Grid {
    fn add(&mut self, point: Point5, heading: u16, section: u32) {
        let (x, y) = meters(point);
        let index = self.marks.len() as u32;
        let next = self.first.insert(key(square(x, y)), index).unwrap_or(NONE);
        self.marks.push(Mark { x: x as f32, y: y as f32, section, next, heading });
    }

    /// The nearest section in this direction, or the one followed so far.
    fn find(&self, point: Point5, heading: u16, followed: u32) -> u32 {
        let (x, y) = meters(point);
        let (column, row) = square(x, y);
        let mut best = (NEAR_METERS, NONE);
        for near in (0..9).map(|i| key((column + i % 3 - 1, row + i / 3 - 1))) {
            let mut at = self.first.get(&near).copied().unwrap_or(NONE);
            while let Some(mark) = self.marks.get(at as usize) {
                at = mark.next;
                let away = (f64::from(mark.x) - x).hypot(f64::from(mark.y) - y);
                if away > NEAR_METERS || turn_between(mark.heading, heading) > NEAR_DEGREES {
                    continue;
                }
                if mark.section == followed {
                    return followed;
                }
                if away < best.0 {
                    best = (away, mark.section);
                }
            }
        }
        best.1
    }
}

/// A shape with its stops: distance and index of each.
struct Way {
    shape: u32,
    trips: u32,
    stops: Vec<(f64, u32)>,
}

/// The shapes used by the buses of some parts of the timetable, the busiest first.
fn ways(t: &Timetable, wanted: &[bool]) -> Vec<Way> {
    let mut found: HashMap<u32, (u32, u32, u32)> = HashMap::new();
    for (index, pattern) in t.patterns.iter().enumerate() {
        let route = &t.routes[pattern.route as usize];
        let is_wanted = wanted.get(route.part as usize) == Some(&true);
        if !is_wanted || kind_bit(route.kind) != BUS || pattern.is_straight != 0 {
            continue;
        }
        let entry = found.entry(pattern.shape).or_insert((0, 0, index as u32));
        entry.0 += pattern.trip_count;
        if pattern.trip_count > entry.1 {
            (entry.1, entry.2) = (pattern.trip_count, index as u32);
        }
    }
    let mut ways: Vec<Way> = found
        .into_iter()
        .map(|(shape, (trips, _, pattern))| {
            let pattern = &t.patterns[pattern as usize];
            let stops = 0..pattern.stop_count;
            let stops = stops.map(|p| (t.along(pattern, p), t.stop_at(pattern, p))).collect();
            Way { shape, trips, stops }
        })
        .collect();
    ways.sort_unstable_by_key(|way| (std::cmp::Reverse(way.trips), way.shape));
    ways
}

/// Where to cut a stretch: at stops, or in equal parts where they are far apart.
fn cuts(stops: &[(f64, u32)], from: f64, to: f64) -> Vec<f64> {
    let mut cuts = vec![from];
    let mut last = from;
    let inside = stops.iter().map(|(along, _)| *along).filter(|a| *a > from && *a < to);
    for next in inside.chain([to]) {
        let is_end = next == to;
        if !is_end && (next - last < SHORTEST || to - next < SHORTEST) {
            continue;
        }
        let parts = ((next - last) / LONGEST).ceil().max(1.0);
        cuts.extend((1..parts as u32).map(|i| last + (next - last) * f64::from(i) / parts));
        cuts.push(next);
        last = next;
    }
    cuts
}

impl Sections {
    fn add(&mut self, points: &[Point5], track: &Track, way: &Way, from: f64, to: f64) -> u32 {
        let index = self.list.len() as u32;
        let (middle, heading) = track.at(f64::midpoint(from, to)).unwrap_or_default();
        let slack = STEP;
        let before = way.stops.iter().rev().find(|(along, _)| *along <= from + slack);
        let after = way.stops.iter().find(|(along, _)| *along >= to - slack);
        self.list.push(Section {
            middle,
            heading,
            length: (to - from) as u16,
            from: before.map_or(NONE, |(_, stop)| *stop),
            to: after.map_or(NONE, |(_, stop)| *stop),
        });
        encode_shape(&slice_shape(points, from, to), &mut self.line_bytes);
        self.line_ends.push(self.line_bytes.len() as u32);
        index
    }

    /// Sections along one shape; makes those that are missing.
    fn walk(&mut self, points: &[Point5], way: &Way, grid: &mut Grid) -> Vec<Span> {
        let track = Track::new(points);
        let steps = (track.length() / STEP) as u32;
        let mut followed = NONE;
        // Runs of the same section, as (section, from, to).
        let mut runs: Vec<(u32, f64, f64)> = Vec::new();
        for step in 0..=steps {
            let along = f64::from(step) * STEP;
            let Some((point, heading)) = track.at(along) else { continue };
            followed = grid.find(point, heading, followed);
            match runs.last_mut() {
                Some(run) if run.0 == followed => run.2 = along + STEP,
                _ => runs.push((followed, along, along + STEP)),
            }
        }
        // Too short to mean anything: another street is being crossed or left.
        runs.retain(|(_, from, to)| to - from >= LEAST);
        let mut spans = Vec::new();
        for (section, from, to) in runs {
            let to = to.min(track.length());
            if section != NONE {
                spans.push(Span::new(section, from, to));
                continue;
            }
            for piece in cuts(&way.stops, from, to).windows(2) {
                let (start, end) = (piece[0], piece[1]);
                let section = self.add(points, &track, way, start, end);
                spans.push(Span::new(section, start, end));
                let count = ((end - start) / STEP) as u32;
                for i in 0..=count {
                    if let Some((point, heading)) = track.at(start + f64::from(i) * STEP) {
                        grid.add(point, heading, section);
                    }
                }
            }
        }
        spans
    }

    /// The streets where enough buses pass at some time of the week to say
    /// anything, for the parts of the timetable that are `wanted`.
    pub fn build(t: &Timetable, wanted: &[bool]) -> Self {
        let mut all = Self::default();
        let mut grid = Grid::default();
        let mut by_shape: HashMap<u32, Vec<Span>> = HashMap::new();
        for way in ways(t, wanted) {
            let points = t.shape(way.shape);
            if points.len() >= 2 {
                by_shape.insert(way.shape, all.walk(&points, &way, &mut grid));
            }
        }
        drop(grid);
        let busiest = frequency::busiest(t, wanted, &by_shape, all.list.len());
        all.keep(&busiest, by_shape, t.shape_ends.len())
    }

    /// Leaves out the sections that could never have a state.
    fn keep(self, busiest: &[u8], by_shape: HashMap<u32, Vec<Span>>, shapes: usize) -> Self {
        let mut network: BTreeMap<(i16, i16), u32> = BTreeMap::new();
        for section in &self.list {
            *network.entry(tile(section.middle)).or_default() += u32::from(section.length);
        }
        let mut kept = Self { network: network.into_iter().collect(), ..Self::default() };
        let mut renamed = vec![NONE; self.list.len()];
        for (old, section) in self.list.iter().enumerate() {
            if busiest[old] < frequency::LEAST_TRIPS {
                continue;
            }
            renamed[old] = kept.list.len() as u32;
            kept.list.push(*section);
            kept.line_bytes.extend(self.line(old as u32));
            kept.line_ends.push(kept.line_bytes.len() as u32);
        }
        for shape in 0..shapes as u32 {
            for span in by_shape.get(&shape).into_iter().flatten() {
                let section = renamed[span.section as usize];
                if section != NONE {
                    kept.spans.push(Span { section, ..*span });
                }
            }
            kept.span_ends.push(kept.spans.len() as u32);
        }
        kept.list.shrink_to_fit();
        kept.line_ends.shrink_to_fit();
        kept.line_bytes.shrink_to_fit();
        kept.spans.shrink_to_fit();
        kept
    }

    /// Metres of streets with a bus around here, whether they are followed or not.
    pub fn network_meters(&self, area: Option<&BBox>) -> u64 {
        let middle = |at: i16| (f64::from(at) + 0.5) * f64::from(TILE) / 1e5;
        let inside = |(lat, lon): (i16, i16)| {
            area.is_none_or(|area| area.contains(middle(lat), middle(lon)))
        };
        self.network.iter().filter(|(at, _)| inside(*at)).map(|(_, m)| u64::from(*m)).sum()
    }

    fn line(&self, section: u32) -> &[u8] {
        let index = section as usize;
        let start = if index == 0 { 0 } else { self.line_ends[index - 1] };
        &self.line_bytes[start as usize..self.line_ends[index] as usize]
    }

    /// The section on the map, in the direction of the buses.
    pub fn points(&self, section: u32) -> Vec<Point5> {
        decode_shape(self.line(section))
    }

    /// Sections along a shape, in order.
    pub fn along(&self, shape: u32) -> &[Span] {
        let index = shape as usize;
        let Some(&end) = self.span_ends.get(index) else { return &[] };
        let start = if index == 0 { 0 } else { self.span_ends[index - 1] };
        &self.spans[start as usize..end as usize]
    }

    /// Bytes held in memory.
    pub fn memory(&self) -> usize {
        self.list.capacity() * size_of::<Section>()
            + self.line_ends.capacity() * 4
            + self.line_bytes.capacity()
            + self.span_ends.capacity() * 4
            + self.spans.capacity() * size_of::<Span>()
            + self.network.capacity() * 8
    }
}
