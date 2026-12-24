//! Development only: a month of made-up history on the real timetable.
//!
//! The recordings last some minutes; this fills the statistics, the zones and
//! the dashboards of a server in replay mode, which answers `demo: true`. The
//! production image is built without this file (see the Dockerfile).
//!
//! Usage: demo_history <timetable.bin> <data dir> <end, unix time> [days]
//!        demo_history accuracy <timetable.bin> <end, unix time>

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use bus_backend::carriers::Registry;
use bus_backend::carriers::model::Capabilities;
use bus_backend::core::circle::Circle;
use bus_backend::core::geo::{Point5, distance};
use bus_backend::core::time::{
    Day, format_day, local_day, local_hour, local_minutes, service_origin,
};
use bus_backend::modules::history::block::{Frame, Point};
use bus_backend::modules::history::model::{BLOCK_SECONDS, STEP_SECONDS};
use bus_backend::modules::history::recorder::History;
use bus_backend::modules::statistics::Stats;
use bus_backend::modules::statistics::model::{Measure, Quarter};
use bus_backend::modules::vehicles::frame::UNKNOWN_BYTE;
use bus_backend::timetable::{Timetable, snapshot};

const MARKER: &str =
    "Synthetic history, made by examples/demo_history.rs. Nothing here was measured.\n";
static CARRIERS: LazyLock<Registry> =
    LazyLock::new(|| Registry::enabled(&[]).expect("all of them"));
const STEPS: i64 = BLOCK_SECONDS / STEP_SECONDS;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Mean 0, deviation about 1.
    fn normal(&mut self) -> f64 {
        (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
    }
}

/// A shape with the distance of each point from its start, in metres.
struct Way {
    points: Vec<(f64, f64)>,
    along: Vec<f64>,
}

impl Way {
    fn new(shape: &[Point5]) -> Self {
        let points: Vec<_> =
            shape.iter().map(|p| (f64::from(p.lat) / 1e5, f64::from(p.lon) / 1e5)).collect();
        let mut along = vec![0.0];
        for pair in points.windows(2) {
            let step = distance(pair[0].0, pair[0].1, pair[1].0, pair[1].1);
            along.push(along[along.len() - 1] + step);
        }
        Self { points, along }
    }

    fn at(&self, meters: f64) -> Option<(f64, f64)> {
        let next =
            self.along.partition_point(|a| *a < meters).clamp(1, self.points.len().max(2) - 1);
        let (a, b) = (self.points.get(next - 1)?, self.points.get(next).or(self.points.first())?);
        let (from, to) = (self.along[next - 1], self.along.get(next).copied().unwrap_or(0.0));
        let share = if to > from { ((meters - from) / (to - from)).clamp(0.0, 1.0) } else { 0.0 };
        Some((a.0 + (b.0 - a.0) * share, a.1 + (b.1 - a.1) * share))
    }
}

/// One trip of one day, as it "happened".
struct Run {
    trip: u32,
    cancelled: bool,
    /// Scheduled and real time at each stop.
    stops: Vec<(i64, i64)>,
}

impl Run {
    fn new(t: &Timetable, trip: u32, service: Day) -> Self {
        let pattern = t.pattern_of(trip);
        let mut random = Random(u64::from(trip) << 20 ^ service as u64);
        let mut line = Random(u64::from(pattern.route) ^ 0x51ed);
        // Each line has its own troubles, each day too.
        let (habit, mut today) = (line.unit() * 1.6, Random(service as u64));
        let weather = 0.7 + today.unit() * 0.7;
        let origin = service_origin(service);
        let scheduled = |p| origin + i64::from(t.departure(trip, p));
        let peak = match local_hour(scheduled(0)) {
            7 | 8 => 1.7,
            16 | 17 => 2.0,
            6 | 9 | 15 | 18 => 1.2,
            _ => 0.6,
        };
        let mut delay = random.normal() * 25.0 + 20.0;
        let pace = habit * peak * weather * (0.5 + random.unit());
        let accident = random.unit() < 0.01;
        let mut last = i64::MIN;
        let stops = (0..pattern.stop_count)
            .map(|p| {
                let real = (scheduled(p) + delay as i64).max(last);
                last = real;
                delay += pace * 3.5 + random.normal() * 14.0;
                if accident && random.unit() < 0.2 {
                    delay += 300.0;
                }
                delay = delay.clamp(-90.0, 3_000.0);
                (scheduled(p), real)
            })
            .collect();
        Self { trip, cancelled: random.unit() < 0.012 + 0.01 * habit, stops }
    }

    /// Place on the shape, in metres, and delay.
    fn place(&self, t: &Timetable, time: i64) -> Option<(f64, i64)> {
        let next = self.stops.partition_point(|(_, real)| *real <= time);
        if next == 0 || next >= self.stops.len() {
            return None;
        }
        let pattern = t.pattern_of(self.trip);
        let ((s0, r0), (s1, r1)) = (self.stops[next - 1], self.stops[next]);
        let (a, b) = (t.along(pattern, next as u32 - 1), t.along(pattern, next as u32));
        // A quarter of the time is spent at the stop.
        let share = ((time - r0) as f64 / (r1 - r0).max(1) as f64 * 1.33 - 0.33).max(0.0);
        let delay = (r0 - s0) as f64 * (1.0 - share) + (r1 - s1) as f64 * share;
        Some((a + (b - a) * share, delay as i64))
    }
}

/// A day of the timetable with the same weekday: it does not go back in time.
/// Some calendars start before the feed itself, which only holds part of the
/// lines on these days.
fn reference(t: &Timetable, day: Day) -> Day {
    let start = t.parts.iter().map(|p| p.dataset_day).fold(t.base_day, Day::max);
    let mut found = day;
    while found < start {
        found += 7;
    }
    // Some public holidays have the service of a Sunday.
    let trips = |d: Day| (0..t.trips.len() as u32).filter(|i| t.trip_runs_on(*i, d)).count();
    if found != day && trips(found) * 10 < trips(found + 14) * 7 { found + 14 } else { found }
}

/// Whether a carrier has some ability; its trips are left out otherwise.
fn has(t: &Timetable, trip: u32, ability: fn(&Capabilities) -> bool) -> bool {
    let owner = CARRIERS.owner(t.text(t.route_of(trip).id));
    owner.is_some_and(|carrier| ability(&carrier.profile().capabilities))
}

fn runs(t: &Timetable, service: Day) -> Vec<Run> {
    let reference = reference(t, service);
    (0..t.trips.len() as u32)
        .filter(|trip| t.trip_runs_on(*trip, reference) && has(t, *trip, |c| c.delays))
        .map(|trip| Run::new(t, trip, service))
        .collect()
}

struct World {
    t: Timetable,
    ways: HashMap<u32, Way>,
}

impl World {
    fn open(path: &str) -> Result<Self> {
        let t = snapshot::load(Path::new(path))?;
        let ways = t.patterns.iter().map(|p| (p.shape, Way::new(&t.shape(p.shape)))).collect();
        Ok(Self { t, ways })
    }

    fn position(&self, run: &Run, time: i64) -> Option<((f64, f64), i64)> {
        let (along, delay) = run.place(&self.t, time)?;
        let way = &self.ways[&self.t.pattern_of(run.trip).shape];
        Some((way.at(along)?, delay))
    }

    /// The frames of a block and the vehicles in them.
    fn block(&self, runs: &[(u32, &Run)], start: i64) -> (Vec<Frame>, HashMap<u32, String>) {
        let t = &self.t;
        let mut routes = HashMap::new();
        let frame = |step: i64| {
            let time = start + step * STEP_SECONDS;
            let mut points = Vec::new();
            let recorded = |run: &Run| has(t, run.trip, |c| c.measured_positions);
            for (vehicle, run) in runs.iter().filter(|(_, run)| recorded(run)) {
                let Some(((lat, lon), delay)) = self.position(run, time) else { continue };
                routes.entry(*vehicle).or_insert_with(|| {
                    t.text(t.routes[t.pattern_of(run.trip).route as usize].id).to_owned()
                });
                points.push(Point {
                    vehicle: *vehicle,
                    lat5: (lat * 1e5) as i32,
                    lon5: (lon * 1e5) as i32,
                    time: time as u32,
                    delay: delay as i16,
                    bearing: UNKNOWN_BYTE,
                    flags: 0,
                });
            }
            Frame { time: time as u32, points }
        };
        let frames = (0..STEPS).map(frame).collect();
        (frames, routes)
    }

    fn quarter(&self, runs: &[(u32, &Run)], start: i64) -> Quarter {
        let t = &self.t;
        let mut quarter = Quarter { steps: (1 << STEPS) - 1, ..Quarter::default() };
        for (_, run) in runs {
            let pattern = t.pattern_of(run.trip);
            let route = t.text(t.routes[pattern.route as usize].id);
            for (position, (scheduled, real)) in (0u32..).zip(&run.stops) {
                let at = if run.cancelled { *scheduled } else { *real };
                if at < start || at >= start + BLOCK_SECONDS {
                    continue;
                }
                quarter.measures.push(Measure {
                    stop: t.text(t.stops[t.stop_at(pattern, position) as usize].id).to_owned(),
                    route: route.to_owned(),
                    minute: local_minutes(*scheduled),
                    delay: (!run.cancelled).then_some((real - scheduled) as i32),
                    main: position == pattern.stop_count / 2,
                });
                let mut random = Random(u64::from(run.trip) << 24 ^ (start as u64) ^ 77);
                if position == pattern.stop_count / 2 && random.unit() < 0.05 {
                    let busy = matches!(local_hour(start), 7 | 8 | 16 | 17);
                    let level = match random.unit() {
                        u if u < 0.15 => 2,
                        u if u < if busy { 0.6 } else { 0.35 } => 1,
                        _ => 0,
                    };
                    quarter.crowding.entry(route.to_owned()).or_default()[level] += 1;
                }
            }
        }
        quarter
    }
}

/// Times without recording: a whole day, an afternoon, and some odd quarters.
fn is_missing(start: i64, end: i64) -> bool {
    let age = local_day(end) - local_day(start);
    let hour = local_hour(start);
    age == 19 || (age == 11 && (10..16).contains(&hour)) || Random(start as u64).unit() < 0.01
}

fn generate(world: &World, data: &Path, end: i64, days: i64) -> Result<()> {
    let demo = data.join("demo");
    std::fs::create_dir_all(&demo)?;
    std::fs::write(demo.join("SYNTHETIC"), MARKER)?;
    let end = end - end.rem_euclid(BLOCK_SECONDS);
    let from = end - days * 86_400;
    let history = History::open(&demo.join("history"), i64::MAX)?;
    let stats = Stats::open(&demo.join("stats"), from)?;
    let mut before: (Day, Vec<Run>) = (0, Vec::new());
    for day in local_day(from)..=local_day(end) {
        let began = Instant::now();
        let yesterday = if before.0 == day - 1 {
            std::mem::take(&mut before.1)
        } else {
            runs(&world.t, day - 1)
        };
        let today = runs(&world.t, day);
        let first = service_origin(day);
        let mut quarters = BTreeMap::new();
        let mut points = 0;
        for start in (first..service_origin(day + 1)).step_by(BLOCK_SECONDS as usize) {
            if start < from || start >= end || is_missing(start, end) {
                continue;
            }
            let near = |r: &&Run| {
                let (first, last) = (r.stops[0], r.stops[r.stops.len() - 1]);
                first.0.min(first.1) < start + BLOCK_SECONDS && last.0.max(last.1) >= start
            };
            // Numbers that differ from one day to the next.
            let number = |day: Day, run: &Run| run.trip * 2 + (day % 2) as u32;
            let old = yesterday.iter().filter(near).map(|r| (number(day - 1, r), r));
            let active: Vec<_> =
                old.chain(today.iter().filter(near).map(|r| (number(day, r), r))).collect();
            quarters.insert(start, world.quarter(&active, start));
            let driving: Vec<_> = active.into_iter().filter(|(_, r)| !r.cancelled).collect();
            let (frames, routes) = world.block(&driving, start);
            points += frames.iter().map(|f| f.points.len()).sum::<usize>();
            history.import(start, frames, routes)?;
        }
        stats.write(&quarters.into_iter().collect::<Vec<_>>())?;
        history.index(from)?;
        println!(
            "{}: {} trips, {points} points, {:.1} s",
            format_day(day),
            today.len(),
            began.elapsed().as_secs_f64()
        );
        before = (day, today);
    }
    Ok(())
}

/// How often the index is wrong about a trip near the edge of the circle, from
/// exact positions, second by second.
fn accuracy(world: &World, end: i64) -> Result<()> {
    let dir = std::env::temp_dir().join(format!("accuracy-{}", std::process::id()));
    let history = History::open(&dir, i64::MAX)?;
    let day = local_day(end) - 1;
    let from = service_origin(day) + 7 * 3_600;
    let to = from + 2 * 3_600;
    let all = runs(&world.t, day);
    let driving: Vec<(u32, &Run)> =
        all.iter().filter(|r| !r.cancelled).map(|r| (r.trip, r)).collect();
    for start in (from..to).step_by(BLOCK_SECONDS as usize) {
        let (frames, routes) = world.block(&driving, start);
        history.import(start, frames, routes)?;
    }
    history.index(from)?;
    let mut random = Random(1);
    let places = [(50.6400, 5.5710), (50.4680, 4.8650), (50.4100, 4.4400), (50.4540, 3.9520)];
    println!("radius  trips  counted  missed  added");
    for radius in [100.0, 250.0, 500.0, 1_000.0, 2_000.0, 5_000.0] {
        let (mut exact, mut counted, mut missed, mut added) = (0, 0, 0, 0);
        for (lat, lon) in places {
            for _ in 0..5 {
                let center = (lat + random.normal() * 0.006, lon + random.normal() * 0.009);
                let circle = Circle::new(center.0, center.1, radius).context("bad circle")?;
                let last = to - STEP_SECONDS;
                let mut real: HashMap<&str, i64> = HashMap::new();
                for (_, run) in &driving {
                    let inside = (from..=last).any(|time| {
                        world
                            .position(run, time)
                            .is_some_and(|(p, _)| distance(center.0, center.1, p.0, p.1) <= radius)
                    });
                    if inside {
                        let t = &world.t;
                        let route = t.text(t.routes[t.pattern_of(run.trip).route as usize].id);
                        *real.entry(route).or_default() += 1;
                        exact += 1;
                    }
                }
                let found = history
                    .passages(&circle, from, last, &[], &AtomicBool::new(false))
                    .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                counted += found.list.len();
                let mut index: HashMap<&str, i64> = HashMap::new();
                for p in &found.list {
                    *index.entry(&found.routes[p.route as usize]).or_default() += 1;
                }
                // By line: a missed trip and an added one on the same line cancel out.
                let lines: std::collections::HashSet<&str> =
                    real.keys().chain(index.keys()).copied().collect();
                for line in lines {
                    let gap = index.get(line).unwrap_or(&0) - real.get(line).unwrap_or(&0);
                    added += gap.max(0);
                    missed += (-gap).max(0);
                }
            }
        }
        println!("{radius:>6}  {exact:>5}  {counted:>7}  {missed:>6}  {added:>5}");
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["accuracy", timetable, end] => accuracy(&World::open(timetable)?, end.parse()?),
        [timetable, data, end] => {
            generate(&World::open(timetable)?, Path::new(data), end.parse()?, 30)
        }
        [timetable, data, end, days] => {
            generate(&World::open(timetable)?, Path::new(data), end.parse()?, days.parse()?)
        }
        _ => bail!("usage: demo_history <timetable.bin> <data dir> <end, unix time> [days]"),
    }
}
