//! Vehicles on the real lines, with the noise and the rhythm of the recordings.

use std::collections::HashMap;

use bus_backend::core::geo::{Point5, Track};
use bus_backend::core::time::{Day, service_origin};
use bus_backend::modules::detours::detector::geometry::{gap, locate, samples};
use bus_backend::modules::detours::model::Fix;
use bus_backend::timetable::Timetable;

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn between(&mut self, from: f64, to: f64) -> f64 {
        from + self.unit() * (to - from)
    }

    pub fn below(&mut self, count: usize) -> usize {
        (self.next() % count.max(1) as u64) as usize
    }

    /// Mean 0, deviation about 1.
    pub fn normal(&mut self) -> f64 {
        (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
    }
}

const NORTH: f64 = 1.0 / 1.111_95;
const EAST: f64 = NORTH / 0.640_1;

pub fn shifted(p: Point5, north: f64, east: f64) -> Point5 {
    Point5 { lat: p.lat + (north * NORTH) as i32, lon: p.lon + (east * EAST) as i32 }
}

/// What the vehicles that match drive instead of a part of their shape.
#[derive(Clone)]
pub struct Closure {
    /// The part of the road, in the direction of the first line.
    pub road: Vec<(Point5, u16)>,
    /// From its start to its end.
    pub around: Vec<Point5>,
    pub from: i64,
    pub until: i64,
    pub one_way: bool,
    /// The end of the line is not reached.
    pub to_end: bool,
}

/// One trip of the simulation.
pub struct Run {
    pub trip: u32,
    pub day: Day,
    /// The way really driven, and the time at each planned distance.
    way: Track,
    /// Distances: planned line, way driven.
    knots: Vec<(f64, f64)>,
    times: Vec<(i64, f64)>,
    delay: i64,
    next_fix: i64,
    last: Option<Fix>,
    /// Away from the line during the closure.
    pub is_diverted: bool,
    /// When it comes back to its line.
    pub back_at: i64,
    pub left_at: i64,
}

fn interpolate(knots: &[(f64, f64)], x: f64) -> f64 {
    let i = knots.partition_point(|k| k.0 <= x).clamp(1, knots.len() - 1);
    let (a, b) = (knots[i - 1], knots[i]);
    if b.0 > a.0 { a.1 + (b.1 - a.1) * ((x - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) } else { b.1 }
}

impl Run {
    pub fn new(
        t: &Timetable,
        trip: u32,
        day: Day,
        closures: &[Closure],
        random: &mut Random,
    ) -> Self {
        let pattern = t.pattern_of(trip);
        let shape = t.shape(pattern.shape);
        let track = Track::new(&shape);
        let delay = (random.normal() * 90.0 + 90.0) as i64;
        let origin = service_origin(day);
        let times: Vec<(i64, f64)> = (0..pattern.stop_count)
            .flat_map(|p| {
                let along = t.along(pattern, p);
                [
                    (origin + i64::from(t.arrival(trip, p)) + delay, along),
                    (origin + i64::from(t.departure(trip, p)) + delay, along),
                ]
            })
            .collect();
        let mut cuts: Vec<(f64, f64, Vec<Point5>)> = Vec::new();
        for closure in closures {
            let forward = locate(&closure.road, &track, 25.0);
            let reversed: Vec<(Point5, u16)> =
                closure.road.iter().rev().map(|(p, h)| (*p, (h + 180) % 360)).collect();
            let backward = || {
                let place = (!closure.one_way).then(|| locate(&reversed, &track, 25.0))??;
                Some((place, closure.around.iter().rev().copied().collect::<Vec<_>>()))
            };
            let found = forward.map(|place| (place, closure.around.clone())).or_else(backward);
            let Some(((from, to), around)) = found else { continue };
            let at = times.iter().find(|(_, along)| *along >= from).map_or(0, |(time, _)| *time);
            let is_apart = cuts.iter().all(|c| to < c.0 - 50.0 || from > c.1 + 50.0);
            // To the depot or to another terminus: only those that end there.
            let is_end = closure.to_end && to < track.length() - 150.0;
            if is_end {
                continue;
            }
            if (closure.from..closure.until).contains(&at) && to > from + 50.0 && is_apart {
                cuts.push((from, to, around));
            }
        }
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut points, mut knots, mut driven) = (Vec::new(), vec![(0.0, 0.0)], 0.0);
        let mut start = 0.0;
        for (from, to, around) in &cuts {
            let before = bus_backend::core::geo::slice_shape(&shape, start, *from);
            driven += from - start;
            knots.push((*from, driven));
            points.extend(before);
            points.extend(around);
            driven += around.windows(2).map(|w| gap(w[0], w[1])).sum::<f64>();
            knots.push((*to, driven));
            start = *to;
        }
        points.extend(bus_backend::core::geo::slice_shape(&shape, start, track.length()));
        knots.push((track.length(), driven + track.length() - start));
        let time_at = |along: f64| {
            times.iter().find(|(_, a)| *a >= along).map_or(times[times.len() - 1].0, |x| x.0)
        };
        Self {
            trip,
            day,
            way: Track::new(&points),
            is_diverted: !cuts.is_empty(),
            left_at: cuts.first().map_or(0, |c| time_at(c.0)),
            back_at: cuts.last().map_or(0, |c| time_at(c.1)),
            knots,
            next_fix: times[0].0 - 120 + random.below(20) as i64,
            times,
            delay,
            last: None,
        }
    }

    pub fn is_over(&self, now: i64) -> bool {
        now > self.times[self.times.len() - 1].0 + 180
    }

    pub fn begins(&self) -> i64 {
        self.times[0].0 - 120
    }

    /// When it left the line and came back, with the delay of another copy.
    pub fn shifted_to(&self, other: &Self) -> (i64, i64) {
        let shift = other.delay - self.delay;
        if self.is_diverted { (self.left_at + shift, self.back_at + shift) } else { (0, 0) }
    }

    fn place(&self, time: i64) -> f64 {
        let i = self.times.partition_point(|x| x.0 <= time).clamp(1, self.times.len() - 1);
        let (a, b) = (self.times[i - 1], self.times[i]);
        let share = if b.0 > a.0 {
            ((time - a.0) as f64 / (b.0 - a.0) as f64).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let along = a.1 + (b.1 - a.1) * share;
        interpolate(&self.knots, along)
    }

    /// The last position known at a time, as the operator would publish it.
    pub fn fix(&mut self, now: i64, random: &mut Random, canyon: f64) -> Option<Fix> {
        while self.next_fix <= now {
            let time = self.next_fix;
            // Measured: 13, 17, 29 and 40 s at 10, 50, 75 and 99 %.
            self.next_fix += match random.unit() {
                x if x < 0.6 => random.between(12.0, 18.0),
                x if x < 0.97 => random.between(18.0, 34.0),
                _ => random.between(34.0, 120.0),
            } as i64;
            let (point, heading) = self.way.at(self.place(time))?;
            let ahead = self.way.at(self.place(time + 10))?.0;
            let speed = (gap(point, ahead) * 0.36).min(120.0);
            // 95 % within 10 m; the rest up to 60 m.
            let noise = match random.unit() {
                x if x < canyon => random.between(30.0, 110.0),
                x if x < 0.96 => 4.0,
                x if x < 0.995 => 18.0,
                _ => 45.0,
            };
            let (north, east) = (random.normal() * noise, random.normal() * noise);
            self.last = Some(Fix {
                trip: self.trip,
                day: self.day,
                point: shifted(point, north * 0.8, east * 0.8),
                time,
                bearing: Some(
                    (i32::from(heading) + (random.normal() * 8.0) as i32).rem_euclid(360) as u16,
                ),
                speed_kmh: Some(speed as u8),
            });
        }
        self.last
    }
}

/// Trips of a day that pass a place, found by their pattern.
pub fn trips_through(t: &Timetable, active: &[u32], road: &[(Point5, u16)]) -> Vec<u32> {
    let mut known: HashMap<u32, bool> = HashMap::new();
    let mut passes = |trip: u32| {
        let pattern = t.pattern_of(trip);
        *known.entry(pattern.shape).or_insert_with(|| {
            let shape = t.shape(pattern.shape);
            let (first, last) = (road[0].0, road[road.len() - 1].0);
            let near = |p: Point5| shape.windows(2).any(|w| near_segment(p, w[0], w[1]));
            pattern.is_straight == 0 && near(first) && near(last)
        })
    };
    active.iter().copied().filter(|trip| passes(*trip)).collect()
}

fn near_segment(p: Point5, a: Point5, b: Point5) -> bool {
    let margin = 40;
    p.lat >= a.lat.min(b.lat) - margin
        && p.lat <= a.lat.max(b.lat) + margin
        && p.lon >= a.lon.min(b.lon) - margin
        && p.lon <= a.lon.max(b.lon) + margin
}

/// A way around a road: out at an angle, along, and back, with uneven corners.
pub fn around(road: &[(Point5, u16)], random: &mut Random) -> Vec<Point5> {
    let (start, end) = (road[0].0, road[road.len() - 1].0);
    let north = f64::from(end.lat - start.lat) / NORTH;
    let east = f64::from(end.lon - start.lon) / EAST;
    let length = north.hypot(east).max(1.0);
    let side = if random.unit() < 0.5 { 1.0 } else { -1.0 };
    let width = side * random.between(130.0, 500.0);
    let (across_north, across_east) = (-east / length * width, north / length * width);
    let mut points = vec![start];
    for share in [0.05, 0.3, 0.55, 0.8, 0.96] {
        let share = share + random.between(-0.03, 0.03);
        let bulge = random.between(0.85, 1.15);
        points.push(shifted(
            start,
            north * share + across_north * bulge,
            east * share + across_east * bulge,
        ));
    }
    points.push(end);
    points
}

/// A part of the line of a trip, away from its ends.
pub fn road_of(t: &Timetable, trip: u32, random: &mut Random) -> Option<Vec<(Point5, u16)>> {
    let track = Track::new(&t.shape(t.pattern_of(trip).shape));
    let length = random.between(300.0, 1_800.0);
    let room = track.length() - length - 1_200.0;
    let from = 600.0 + random.between(0.0, room.max(0.0));
    let road = (room > 0.0).then(|| samples(&track, from, from + length, 50.0))?;
    // Not a loop: the way around must go somewhere.
    let direct = gap(road[0].0, road[road.len() - 1].0);
    (direct > length * 0.6).then_some(road)
}
