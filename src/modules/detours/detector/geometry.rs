//! Distances on the small scale of a town.

use crate::core::geo::{Point5, Track, distance};

pub fn gap(a: Point5, b: Point5) -> f64 {
    let degrees = |v: i32| f64::from(v) / 1e5;
    distance(degrees(a.lat), degrees(a.lon), degrees(b.lat), degrees(b.lon))
}

pub fn length(line: &[Point5]) -> f64 {
    line.windows(2).map(|w| gap(w[0], w[1])).sum()
}

/// Between two headings, 0 to 180 degrees.
pub fn turn(a: u16, b: u16) -> u16 {
    let difference = a.abs_diff(b) % 360;
    difference.min(360 - difference)
}

/// Distance from a point to a line, and the length of its nearest segment.
pub fn to_line(p: Point5, line: &[Point5]) -> (f64, f64) {
    let scale = |q: Point5| {
        // Around `p`, in metres.
        let north = f64::from(q.lat - p.lat) * 1.111_95;
        let east = f64::from(q.lon - p.lon) * 1.111_95 * 0.640_1;
        (east, north)
    };
    let mut best = match line {
        [] => (f64::INFINITY, 0.0),
        [only, ..] => (gap(p, *only), 0.0),
    };
    for pair in line.windows(2) {
        let (a, b) = (scale(pair[0]), scale(pair[1]));
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let squared = dx * dx + dy * dy;
        let t =
            if squared > 0.0 { (-(a.0 * dx + a.1 * dy) / squared).clamp(0.0, 1.0) } else { 0.0 };
        let offset = (a.0 + t * dx).hypot(a.1 + t * dy);
        if offset < best.0 {
            best = (offset, squared.sqrt());
        }
    }
    best
}

/// Points of a track at regular distances, both ends included.
pub fn samples(track: &Track, from: f64, to: f64, step: f64) -> Vec<(Point5, u16)> {
    let count = ((to - from) / step).ceil().clamp(1.0, 200.0) as u32;
    let at = |i: u32| track.at(from + (to - from) * f64::from(i) / f64::from(count));
    (0..=count).filter_map(at).collect()
}

/// Where a part of one track lies on another one, when all of it does, in the
/// same direction.
pub fn locate(part: &[(Point5, u16)], on: &Track, tolerance: f64) -> Option<(f64, f64)> {
    let (first, rest) = part.split_first()?;
    // A line may pass twice at the first point: the start that leads to the rest.
    let mut from = 0.0;
    for _ in 0..4 {
        let start = first_near(on, first.0, first.1, from, tolerance)?;
        let mut last = start;
        let follows = rest.iter().all(|(point, _)| {
            let found = on.project(*point, last, last + 1_000.0);
            let found = found.filter(|p| p.offset <= tolerance);
            last = found.map_or(last, |p| p.along);
            found.is_some()
        });
        if follows {
            return Some((start, last));
        }
        from = start + 100.0;
    }
    None
}

/// First place of a track near a point, in about the same direction.
fn first_near(on: &Track, point: Point5, heading: u16, from: f64, tolerance: f64) -> Option<f64> {
    const WINDOW: f64 = 400.0;
    let mut start = from;
    while start < on.length() {
        let found = on.project(point, start, start + WINDOW);
        if let Some(place) = found.filter(|p| p.offset <= tolerance)
            && on.at(place.along).is_some_and(|(_, there)| turn(there, heading) <= 60)
        {
            return Some(place.along);
        }
        start += WINDOW;
    }
    None
}

/// West, south, east, north, in units of 1e-5 degree.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub west: i32,
    pub south: i32,
    pub east: i32,
    pub north: i32,
}

impl Bounds {
    pub fn of<'a>(points: impl IntoIterator<Item = &'a Point5>) -> Option<Self> {
        let mut points = points.into_iter();
        let first = points.next()?;
        let start = Self { west: first.lon, east: first.lon, south: first.lat, north: first.lat };
        Some(points.fold(start, |b, p| Self {
            west: b.west.min(p.lon),
            east: b.east.max(p.lon),
            south: b.south.min(p.lat),
            north: b.north.max(p.lat),
        }))
    }

    /// `margin` in units of 1e-5 degree, about a metre.
    pub fn is_near(&self, p: Point5, margin: i32) -> bool {
        p.lon >= self.west - margin
            && p.lon <= self.east + margin
            && p.lat >= self.south - margin
            && p.lat <= self.north + margin
    }

    pub fn degrees(&self) -> [f64; 4] {
        [self.west, self.south, self.east, self.north].map(|v| f64::from(v) / 1e5)
    }
}
