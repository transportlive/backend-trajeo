//! The road seen from the buses: made-up buses on a small network, up to the
//! answers over HTTP.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fmt::Write;
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use bus_backend::core::clock::Clock;
use bus_backend::core::config::TrafficMode;
use bus_backend::core::geo::{Point5, Track};
use bus_backend::core::time::service_origin;
use bus_backend::modules::traffic::follow::Reading;
use bus_backend::modules::traffic::model::{State, Verdict};
use bus_backend::modules::traffic::{Traffic, service};
use bus_backend::testing::{DAY, fixture, network_of};
use bus_backend::timetable::Timetable;
use common::*;
use serde_json::json;

const MINUTE: i64 = 60;
const EIGHT: i64 = 8 * 3_600;
/// Metres in a second when nothing is in the way.
const SPEED: f64 = 8.0;

/// Line R1 with a bus every five minutes from 08:00 to 11:00, in both directions of
/// the same street: "tec:go0-A" leaves at 08:00, "tec:back0-A" too.
fn busy_line() -> Timetable {
    let mut files = fixture();
    let shapes = files.get_mut("shapes.txt").unwrap();
    shapes.push_str(",back,50.0,4.03,1\n,back,50.0,4.0,2\n");
    let mut trips = String::new();
    let mut times = String::new();
    for index in 0..36 {
        for (name, shape, stops) in [("go", "one", "ABCD"), ("back", "back", "DCBA")] {
            let trip = format!("gt:tec:{name}{index}-A");
            writeln!(trips, "gr:tec:R1,week,{trip},{shape},X,0").unwrap();
            for (position, stop) in stops.chars().enumerate() {
                let minutes = 8 * 60 + index * 5 + position * 2;
                let time = format!("{:02}:{:02}:00", minutes / 60, minutes % 60);
                writeln!(times, "{time},{time},0,0,gs:tec:{stop},{position},{trip}").unwrap();
            }
        }
    }
    files.get_mut("trips.txt").unwrap().push_str(&trips);
    files.get_mut("stop_times.txt").unwrap().push_str(&times);
    network_of(files).0
}

/// What slows the buses: from and to on the line in metres, direction, times.
#[derive(Clone, Copy)]
struct Queue {
    direction: &'static str,
    from: f64,
    to: f64,
    since: i64,
    until: i64,
    factor: f64,
}

/// A bus that stands: which one, where, and how long.
type Stand = (&'static str, u32, f64, i64);

struct Street {
    t: Arc<Timetable>,
    traffic: Traffic,
    /// Direction, number, metres from the start.
    buses: Vec<(&'static str, u32, f64)>,
    queues: Vec<Queue>,
    stands: Vec<Stand>,
    /// One bus out of this many runs.
    one_in: u32,
    /// Metres between the buses and the street.
    aside: f64,
    seconds: i64,
}

impl Street {
    fn new() -> Self {
        Self {
            t: Arc::new(busy_line()),
            traffic: Traffic::open(TrafficMode::On, None).unwrap(),
            buses: Vec::new(),
            queues: Vec::new(),
            stands: Vec::new(),
            one_in: 1,
            aside: 0.0,
            seconds: 0,
        }
    }

    /// Lets the time pass until so many minutes after 08:00, a reading every 20 s.
    fn until(&mut self, minutes: i64) -> &mut Self {
        while self.seconds < minutes * MINUTE {
            self.second();
        }
        self
    }

    fn second(&mut self) {
        let now = self.seconds;
        self.seconds += 1;
        if now % (5 * MINUTE) == 0 {
            let index = (now / (5 * MINUTE)) as u32;
            if index.is_multiple_of(self.one_in) {
                self.buses.extend([("go", index, 0.0), ("back", index, 0.0)]);
            }
        }
        let mut readings = Vec::new();
        for (direction, index, along) in &mut self.buses {
            let here = |q: &&Queue| {
                q.direction == *direction
                    && (q.from..q.to).contains(along)
                    && (q.since..q.until).contains(&(now / MINUTE))
            };
            let factor = self.queues.iter().find(here).map_or(1.0, |q| q.factor);
            let stand = self
                .stands
                .iter_mut()
                .find(|s| (s.0, s.1) == (*direction, *index) && *along >= s.2 && s.3 > 0);
            match stand {
                Some(stand) => stand.3 -= 1,
                None => *along += SPEED / factor,
            }
            if (now + i64::from(*index) * 7) % 20 != 0 {
                continue;
            }
            let trip = self.t.find_trip(&format!("tec:{direction}{index}-A")).unwrap();
            let pattern = self.t.pattern_of(trip);
            let track = Track::new(&self.t.shape(pattern.shape));
            let (point, _) = track.at(*along).unwrap();
            let aside = (self.aside / 1.1) as i32;
            readings.push(Reading {
                trip,
                day: DAY,
                point: Point5 { lat: point.lat + aside, ..point },
                next: (0..pattern.stop_count)
                    .find(|&p| self.t.along(pattern, p) >= *along)
                    .unwrap_or(pattern.stop_count),
                time: service_origin(DAY) + EIGHT + now,
            });
        }
        self.buses.retain(|bus| bus.2 < 2_200.0);
        let time = service_origin(DAY) + EIGHT + now;
        let parts = vec![true; self.t.parts.len()];
        self.traffic.observe(&self.t, &parts, readings.into_iter(), time);
    }

    /// State of the section around a point of the line, seen from its start.
    fn state(&self, direction: &str, along: f64) -> Option<State> {
        self.verdict(direction, along).map(|v| v.state)
    }

    fn verdict(&self, direction: &str, along: f64) -> Option<Verdict> {
        let published = self.traffic.published();
        let trip = self.t.find_trip(&format!("tec:{direction}0-A")).unwrap();
        let spans = published.sections.along(self.t.pattern_of(trip).shape);
        let span = spans.iter().find(|s| (s.start()..s.end()).contains(&along))?;
        published.verdicts.iter().find(|v| v.section == span.section).copied()
    }
}

/// Between the second and the third stop, 715 and 1,430 m from the start.
const QUEUE: Queue =
    Queue { direction: "go", from: 760.0, to: 1_380.0, since: 30, until: 70, factor: 4.0 };

#[test]
fn a_free_street_is_free_once_three_buses_passed() {
    let mut street = Street::new();
    assert_eq!(street.until(9).state("go", 900.0), None, "one bus is not enough");
    assert_eq!(street.until(20).state("go", 900.0), Some(State::Free));
    assert_eq!(street.state("back", 900.0), Some(State::Free));
}

#[test]
fn a_queue_is_seen_in_its_direction_only_then_forgotten() {
    let mut street = Street::new();
    street.queues.push(QUEUE);
    assert_eq!(street.until(30).state("go", 900.0), Some(State::Free));
    street.until(55);
    assert_eq!(street.state("go", 900.0), Some(State::Jammed));
    assert_eq!(street.state("go", 300.0), Some(State::Free), "before the queue");
    // The same place from the other end of the street.
    assert_eq!(street.state("back", 2_145.0 - 900.0), Some(State::Free));
    let verdict = street.verdict("go", 900.0).unwrap();
    assert!(verdict.trips >= 3 && verdict.halves >= 6 && verdict.minutes <= 20, "{verdict:?}");
    assert_eq!(street.until(100).state("go", 900.0), Some(State::Free));
}

#[test]
fn one_bus_that_stands_is_not_a_queue() {
    for place in [
        1_000.0, // Broken down between two stops.
        1_430.0, // Break of the driver, or long stop.
    ] {
        let mut street = Street::new();
        street.stands.push(("go", 4, place, 15 * MINUTE));
        for minutes in 20..60 {
            let state = street.until(minutes).state("go", place - 50.0);
            assert_ne!(state, Some(State::Slow), "{place} at {minutes}");
            assert_ne!(state, Some(State::Jammed), "{place} at {minutes}");
        }
    }
}

#[test]
fn long_stops_of_every_bus_are_not_a_queue() {
    let mut street = Street::new();
    street.stands = (0..12).map(|index| ("go", index, 715.0, 2 * MINUTE)).collect();
    street.until(50);
    assert_eq!(street.state("go", 650.0), Some(State::Free));
    assert_eq!(street.state("go", 800.0), Some(State::Free));
}

#[test]
fn few_buses_or_buses_elsewhere_say_nothing() {
    let mut sparse = Street::new();
    sparse.one_in = 3;
    let mut away = Street::new();
    away.aside = 60.0;
    for street in [&mut sparse, &mut away] {
        for minutes in 10..60 {
            street.until(minutes);
            assert!(street.traffic.published().verdicts.is_empty(), "at {minutes}");
        }
    }
}

#[test]
fn a_replay_that_starts_again_forgets_its_end() {
    let mut street = Street::new();
    street.until(30);
    assert!(!street.traffic.published().verdicts.is_empty());
    street.seconds = 0;
    street.buses.clear();
    street.until(1);
    assert!(street.traffic.published().verdicts.is_empty());
}

/// Publishes a bus of the line at each step, as the poller does.
fn drive(bench: &mut Bench, minutes: std::ops::Range<i64>) {
    for step in minutes.start * 3..minutes.end * 3 {
        let time = service_origin(DAY) + EIGHT + step * 20;
        let clock = step * 20;
        let running = (0..36).map(|i| (i, clock - i * 5 * MINUTE)).filter(|b| b.1 >= 0);
        let place = |(index, age): (i64, i64)| (index, age as f64 * SPEED / 71_700.0);
        let buses = running.map(place).filter(|(_, east)| *east < 0.03);
        let buses =
            buses.map(|(i, east)| bus(&format!("tec:go{i}-A"), "tec:R1", 50.0, 4.0 + east, time));
        bench.engine.set_vehicles("tec", time, buses.collect());
        let state = bench.engine.refresh(time);
        service::observe(&bench.app.traffic, &state, time);
        bench.app.publish(state);
    }
}

fn bench(settings: &[(&str, &str)]) -> Bench {
    let clock = Clock::Fixed(service_origin(DAY) + EIGHT);
    Bench::of(settings, clock, busy_line(), bus_backend::testing::carriers())
}

const ALL: &str = "/v1/traffic?bbox=3.9,49.9,4.1,50.1&zoom=14";

#[tokio::test]
async fn the_layer_is_off_unless_asked_for() {
    for (settings, learns) in [(vec![], false), (vec![("TRAFFIC_ENABLED", "learn")], true)] {
        let bench = bench(&settings);
        assert_eq!(bench.get(ALL).await.code(), "not_found");
        assert_eq!(bench.get("/v1/config").await.expect(200)["trafficEnabled"], false);
        assert_eq!(bench.app.traffic.mode == TrafficMode::Learn, learns);
    }
}

#[tokio::test]
async fn sections_over_http() {
    let mut bench = bench(&[("TRAFFIC_ENABLED", "true")]);
    assert_eq!(bench.get("/v1/config").await.expect(200)["trafficEnabled"], true);
    let empty = bench.get(ALL).await.expect(200);
    assert_eq!((&empty["time"], &empty["items"]), (&json!(null), &json!([])));

    drive(&mut bench, 0..25);
    let answer = bench.get(ALL).await;
    assert_eq!(answer.headers["cache-control"], "public, max-age=20");
    let tag = answer.headers["etag"].to_str().unwrap().to_owned();
    let answer = answer.expect(200);
    assert_eq!((&answer["demo"], &answer["windowMinutes"]), (&json!(true), &json!(20)));
    let items = answer["items"].as_array().unwrap();
    assert!(!items.is_empty());
    let item = &items[0];
    assert_eq!((&item["state"], &item["reference"]), (&json!("free"), &json!("timetable")));
    assert!(item["trips"].as_u64().unwrap() >= 3, "{item}");
    assert!(item["line"].is_string() && item["from"].is_string(), "{item}");
    // Nothing leads to one bus.
    let keys: Vec<&String> = item.as_object().unwrap().keys().collect();
    let expected = ["from", "id", "line", "minutes", "ratio", "reference", "state", "to", "trips"];
    assert_eq!(keys, expected);
    let area = &answer["area"];
    assert!(area["servedMeters"].as_u64() > area["freeMeters"].as_u64(), "{area}");
    assert_eq!(area["jammedMeters"], 0);

    let ask = async |path: &str| {
        let request = Request::get(path).header("if-none-match", &tag);
        bench.send(request.body(Body::empty()).unwrap()).await.status.as_u16()
    };
    assert_eq!(ask(ALL).await, 304);
    assert_eq!(ask("/v1/traffic?bbox=3.9,49.9,4.1,50.2&zoom=14").await, 200);

    let elsewhere = bench.get("/v1/traffic?bbox=5,50.5,5.1,50.6").await.expect(200);
    assert_eq!((&elsewhere["items"], &elsewhere["area"]["servedMeters"]), (&json!([]), &json!(0)));
    for bad in ["", "?bbox=1,2,3", "?bbox=4,50,5,51&zoom=99", "?bbox=4,50,5,51&zoom=x"] {
        assert_eq!(bench.get(&format!("/v1/traffic{bad}")).await.code(), "bad_request", "{bad}");
    }
}

#[tokio::test]
async fn only_real_traffic_is_learnt() {
    for (mode, is_kept) in [("replay", false), ("live", true)] {
        let settings =
            [("TRAFFIC_ENABLED", "learn"), ("FEED_MODE", mode), ("BMC_PARTNER_KEY", "local-test")];
        let mut bench = bench(&settings);
        drive(&mut bench, 0..15);
        bench.app.traffic.save().unwrap();
        let file = bench.dir.path().join("traffic/references.bin");
        assert_eq!(file.is_file(), is_kept, "{mode}");
        assert!(!bench.dir.path().join("demo/traffic").exists());
    }
}
