//! Every figure against a direct computation, then what can go wrong.

mod answers;
mod damage;
mod figures;
mod periods;

use std::path::Path;

use super::NetworkStatistics;
use super::model::LineInfo;
use crate::core::time::{Day, local_time_on, parse_iso_date};
use crate::modules::statistics::model::Measure;

pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, limit: i64) -> i64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(11);
        ((self.0 >> 33) % limit as u64) as i64
    }
}

pub fn day(text: &str) -> Day {
    parse_iso_date(text).unwrap()
}

pub fn info(id: &str, kind: &str, short: &str, long: &str) -> LineInfo {
    LineInfo {
        id: id.into(),
        carrier: id.split(':').next().unwrap().into(),
        kind: kind.into(),
        short_name: short.into(),
        long_name: long.into(),
    }
}

/// Two carriers, three kinds; `red:3` has few trips.
pub fn lines() -> Vec<LineInfo> {
    vec![
        info("red:1", "bus", "1", "Gare - Parc"),
        info("red:2", "tram", "2", "Port - Centre"),
        info("red:3", "bus", "3", "Village - École"),
        info("blue:1", "train", "IC", "Nord -- Sud"),
    ]
}

pub fn open(dir: &Path, now: i64) -> NetworkStatistics {
    let stats = NetworkStatistics::open(dir, now).unwrap();
    stats.learn_lines("v1", lines);
    stats
}

/// A trip of a line; `None` = cancelled.
pub fn trip(route: &str, delay: Option<i32>) -> Measure {
    Measure { stop: String::new(), route: route.into(), minute: 0, delay, main: true }
}

/// What was observed, and when.
pub type Event = (i64, &'static str, Vec<Measure>);

/// A reading of each feed every four minutes, with some trips.
pub fn events(seed: u64, from: Day, to: Day) -> Vec<Event> {
    let mut random = Random(seed);
    let mut list = Vec::new();
    for now in (local_time_on(from, 0)..local_time_on(to + 1, 0)).step_by(240) {
        for carrier in ["red", "blue"] {
            let mut trips = Vec::new();
            for line in lines().iter().filter(|l| l.carrier == carrier) {
                let rare = if line.id == "red:3" { 120 } else { 9 };
                if random.below(rare) == 0 {
                    let delay = (random.below(30) > 0).then(|| (random.below(1_500) - 300) as i32);
                    trips.push(trip(&line.id, delay));
                }
            }
            list.push((now, carrier, trips));
        }
    }
    list
}

/// Plays the events as the server would, with a call to `flush` now and then.
pub fn play(stats: &NetworkStatistics, events: &[Event]) {
    let mut last = events[0].0;
    for (now, carrier, trips) in events {
        if now - last >= 3_000 {
            stats.flush(*now).unwrap();
            last = *now;
        }
        stats.count(*now, *now - 20, carrier, trips);
    }
}

pub fn fill(dir: &Path, events: &[Event]) -> NetworkStatistics {
    let stats = open(dir, events[0].0);
    play(&stats, events);
    stats.flush(events[events.len() - 1].0 + 900).unwrap();
    stats
}
