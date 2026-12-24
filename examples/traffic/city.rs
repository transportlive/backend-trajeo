//! Made-up buses on the real lines, with a road whose state is known.

use std::sync::Arc;

use bus_backend::core::geo::{Point5, Track};
use bus_backend::core::time::{Day, service_origin};
use bus_backend::modules::traffic::follow::Reading;
use bus_backend::modules::traffic::sections::Sections;
use bus_backend::timetable::Timetable;
use bus_backend::timetable::days::DayCache;
use bus_backend::timetable::model::{BUS, kind_bit};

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

    pub fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }

    /// Mean 0, deviation about 1.
    pub fn normal(&mut self) -> f64 {
        (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
    }
}

/// The road: normal speed of each section, and what slows it.
pub struct Road {
    pub sections: Sections,
    /// Seconds for one metre when nothing slows the buses, lights included.
    pub pace: Vec<f64>,
    /// Section, factor, from, to.
    pub events: Vec<(u32, f64, i64, i64)>,
}

impl Road {
    pub fn factor(&self, section: u32, time: i64) -> f64 {
        let here = self.events.iter().filter(|e| e.0 == section && (e.2..e.3).contains(&time));
        here.map(|e| e.1).fold(1.0, f64::max)
    }
}

/// What happens to a bus and not to the road.
#[derive(Clone, Copy, Default)]
pub struct Habits {
    /// Share of the buses that stand 5 to 15 min at one stop: a break, or ahead.
    pub breaks: f64,
    /// Share of the buses that stand 10 to 20 min anywhere.
    pub breakdowns: f64,
}

struct Bus {
    trip: u32,
    day: Day,
    track: Arc<Track>,
    along: f64,
    /// Next stop, next section.
    next: u32,
    span: usize,
    /// Does not move before this.
    until: i64,
    /// One driver is faster than another.
    haste: f64,
    /// Where a light is met on the current section, if any.
    light: Option<f64>,
    breaks_at: u32,
    fails_at: f64,
    reports: i64,
}

pub struct City<'a> {
    t: &'a Timetable,
    /// Trips to start, the last first.
    planned: Vec<(i64, u32, Day)>,
    buses: Vec<Bus>,
    random: Random,
    habits: Habits,
}

impl<'a> City<'a> {
    /// The buses of the wanted parts on some days, those of all days running on
    /// the first one: more days make a denser traffic.
    pub fn new(t: &'a Timetable, wanted: &[bool], days: &[Day], from: i64, to: i64) -> Self {
        let cache = DayCache::default();
        let mut planned = Vec::new();
        for (rank, &day) in days.iter().enumerate() {
            let trips = cache.get(t, day);
            for (index, pattern) in t.patterns.iter().enumerate() {
                let route = &t.routes[pattern.route as usize];
                if !wanted[route.part as usize] || kind_bit(route.kind) != BUS {
                    continue;
                }
                for &trip in trips.of(index as u32) {
                    let start = service_origin(days[0]) + i64::from(t.departure(trip, 0));
                    let start = start + rank as i64 * 137;
                    if (from..to).contains(&start) {
                        planned.push((start, trip, day));
                    }
                }
            }
        }
        planned.sort_unstable_by_key(|p| std::cmp::Reverse(p.0));
        let (buses, random) = (Vec::new(), Random(days[0] as u64));
        Self { t, planned, buses, random, habits: Habits::default() }
    }

    pub fn with(mut self, habits: Habits) -> Self {
        self.habits = habits;
        self
    }

    fn start(&mut self, trip: u32, day: Day, now: i64) {
        let pattern = self.t.pattern_of(trip);
        let track = Arc::new(Track::new(&self.t.shape(pattern.shape)));
        let r = &mut self.random;
        let breaks = r.unit() < self.habits.breaks;
        let fails = r.unit() < self.habits.breakdowns;
        self.buses.push(Bus {
            trip,
            day,
            along: self.t.along(pattern, 0),
            next: 1,
            span: 0,
            until: now,
            haste: (r.normal() * 0.13).exp(),
            light: None,
            breaks_at: if breaks { 1 + r.next() as u32 % pattern.stop_count } else { 0 },
            fails_at: if fails { r.unit() * track.length() } else { f64::INFINITY },
            reports: now + r.between(0.0, 20.0) as i64,
            track,
        });
    }

    /// One second. Gives the positions that the operator would publish.
    pub fn step(&mut self, road: &Road, now: i64, mut report: impl FnMut(Reading)) {
        while self.planned.last().is_some_and(|p| p.0 <= now) {
            let Some((_, trip, day)) = self.planned.pop() else { break };
            self.start(trip, day, now);
        }
        let (t, r) = (self.t, &mut self.random);
        self.buses.retain_mut(|bus| {
            let pattern = t.pattern_of(bus.trip);
            let spans = road.sections.along(pattern.shape);
            while spans.get(bus.span).is_some_and(|s| s.end() <= bus.along) {
                bus.span += 1;
                bus.light = None;
                if let Some(s) = spans.get(bus.span).filter(|_| r.unit() < 0.3) {
                    bus.light = Some(r.between(s.start(), s.end()));
                }
            }
            let span = spans.get(bus.span).filter(|s| s.start() <= bus.along);
            let factor = span.map_or(1.0, |s| road.factor(s.section, now));
            if now >= bus.until {
                let pace = span.map_or(0.1, |s| road.pace[s.section as usize]);
                bus.along += 1.0 / (pace * factor * bus.haste);
                if bus.light.is_some_and(|light| bus.along >= light) {
                    bus.light = None;
                    bus.until = now + (r.between(5.0, 45.0) * factor) as i64;
                }
                if bus.along >= bus.fails_at {
                    bus.fails_at = f64::INFINITY;
                    bus.until = now + r.between(600.0, 1_200.0) as i64;
                }
                if bus.next < pattern.stop_count && bus.along >= t.along(pattern, bus.next) {
                    if bus.next == bus.breaks_at {
                        bus.until = now + r.between(300.0, 900.0) as i64;
                    } else if r.unit() < 0.4 {
                        bus.until = now + r.between(6.0, 25.0) as i64;
                    }
                    bus.next += 1;
                }
            }
            if now >= bus.reports {
                bus.reports = now + r.between(13.0, 24.0) as i64 + i64::from(r.unit() < 0.1) * 15;
                if let Some((point, _)) = bus.track.at(bus.along) {
                    let mut noise = || (r.normal() * 5.0) as i32;
                    let point = Point5 { lat: point.lat + noise(), lon: point.lon + noise() };
                    let (trip, day, next) = (bus.trip, bus.day, bus.next);
                    report(Reading { trip, day, point, next, time: now });
                }
            }
            bus.along < bus.track.length() - 5.0 && bus.next < pattern.stop_count
        });
    }

    pub fn running(&self) -> usize {
        self.buses.len()
    }
}
