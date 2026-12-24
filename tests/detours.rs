//! Detours, from the positions of the vehicles to the answers of the API.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::fmt::Write;

use bus_backend::carriers::model::RawVehicle;
use bus_backend::core::clock::Clock;
use bus_backend::core::geo::{Point5, distance};
use bus_backend::core::time::service_origin;
use bus_backend::modules::detours::Detours;
use bus_backend::testing::{DAY, fixture, network_of};
use bus_backend::timetable::Timetable;
use common::{Bench, bus};
use serde_json::{Value, json};

const HOUR: i64 = 3_600;

/// A bus of R1 every ten minutes from 08:00 to 16:00: A, B, C, D in six minutes.
fn busy_line() -> Timetable {
    let mut files: HashMap<&'static str, String> = fixture();
    let trips = files.get_mut("trips.txt").unwrap();
    for n in 0..48 {
        writeln!(trips, "gr:tec:R1,week,gt:tec:{}-B,one,Parc,0", 100 + n).unwrap();
    }
    let times = files.get_mut("stop_times.txt").unwrap();
    for n in 0..48 {
        for (i, stop) in ["A", "B", "C", "D"].iter().enumerate() {
            let minute = 480 + n * 10 + i * 2;
            let clock = format!("{:02}:{:02}:00", minute / 60, minute % 60);
            let row = format!("{clock},{clock},0,0,gs:tec:{stop},{},gt:tec:{}-B", i + 1, 100 + n);
            writeln!(times, "{row}").unwrap();
        }
    }
    network_of(files).0
}

const PLANNED: [(f64, f64); 2] = [(50.0, 4.0), (50.0, 4.03)];
/// Leaves after B, 330 m further north, and joins again before D.
const AROUND: [(f64, f64); 6] =
    [(50.0, 4.0), (50.0, 4.0135), (50.003, 4.0135), (50.003, 4.0265), (50.0, 4.0265), (50.0, 4.03)];

struct Road {
    bench: Bench,
    way: HashMap<i64, &'static [(f64, f64)]>,
    /// The detours of the server that started again.
    restarted: Option<Detours>,
}

fn place(way: &[(f64, f64)], mut share: f64) -> (f64, f64) {
    let length = |a: (f64, f64), b: (f64, f64)| distance(a.0, a.1, b.0, b.1);
    share *= way.windows(2).map(|w| length(w[0], w[1])).sum::<f64>();
    for w in way.windows(2) {
        let part = length(w[0], w[1]);
        if share <= part {
            let t = share / part;
            return (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
        }
        share -= part;
    }
    way[way.len() - 1]
}

impl Road {
    fn new() -> Self {
        let clock = Clock::Fixed(service_origin(DAY) + 9 * HOUR);
        let bench = Bench::of(&[], clock, busy_line(), bus_backend::testing::carriers());
        Self { bench, way: HashMap::new(), restarted: None }
    }

    /// Lets the buses drive between two times, given in minutes after 08:00.
    fn drive(&mut self, from: i64, to: i64) {
        let origin = service_origin(DAY) + 8 * HOUR;
        for step in from * 3..to * 3 {
            let clock = step * 20;
            let mut buses: Vec<RawVehicle> = Vec::new();
            for n in 0..48 {
                // Not all at the same moment, nor exactly on the line.
                let elapsed = clock - n * 600 - (n * 7) % 20;
                if (5..=360).contains(&elapsed) {
                    let way = self.way.get(&n).copied().unwrap_or(&PLANNED);
                    let (lat, lon) = place(way, elapsed as f64 / 360.0);
                    let noise = f64::from((n * 31 + step * 17) as i32 % 9 - 4) * 1e-5;
                    let trip = format!("tec:{}-B", 100 + n);
                    let mut bus = bus(&trip, "tec:R1", lat + noise, lon, origin + clock);
                    bus.bearing = None;
                    buses.push(bus);
                }
            }
            let now = origin + clock + 5;
            self.bench.engine.set_vehicles("tec", now, buses);
            let state = self.bench.engine.refresh(now);
            let app = &self.bench.app;
            self.restarted.as_ref().unwrap_or(&app.detours).observe(&state, &app.carriers, now);
        }
    }

    async fn get(&self, query: &str) -> Value {
        self.bench.get(&format!("/v1/detours{query}")).await.expect(200)
    }
}

#[tokio::test]
async fn a_detour_opens_with_the_third_bus_and_closes_with_the_third_normal_one() {
    let mut road = Road::new();
    (3..9).for_each(|n| _ = road.way.insert(n, &AROUND));
    road.drive(0, 48);
    assert_eq!(road.get("").await["detours"], json!([]), "two buses are not enough");
    road.drive(48, 58);
    let list = road.get("").await;
    let detour = &list["detours"][0];
    assert_eq!(detour["state"], "active", "{list}");
    assert_eq!((&detour["vehicles"], &detour["demo"]), (&json!(3), &json!(false)));
    assert_eq!(detour["confidence"], "medium");
    assert_eq!(detour["ways"][0]["lines"][0]["routeId"], "tec:R1");
    let stops = detour["stops"].as_array().unwrap();
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0]["id"], "tec:C");
    assert_eq!(detour["since"].as_i64().unwrap() % 300, 0, "times are rounded");

    // The questions of the pages: a line, a stop, its station, a trip.
    for (query, count) in [
        ("?routes=tec:R1", 1),
        ("?routes=tec:R2", 0),
        ("?stops=tec:C", 1),
        ("?stops=tec:s-c", 1),
        ("?stops=tec:B", 0),
        ("?trips=tec:120-B", 1),
        ("?trips=tec:3-A", 0),
        ("?bbox=4.01,49.99,4.02,50.01", 1),
        ("?bbox=4.1,49.99,4.2,50.01", 0),
        ("?carriers=tec", 1),
        ("?carriers=sncb", 0),
        ("?kinds=train", 0),
        ("?source=observed", 1),
        ("?source=announced", 0),
    ] {
        let found = road.get(query).await["detours"].as_array().unwrap().len();
        assert_eq!(found, count, "{query}");
    }
    let passage = &road.get("?trips=tec:120-B").await["detours"][0]["passages"][0];
    assert_eq!(passage["missedStopIds"], json!(["tec:C"]));
    assert_eq!(
        (&passage["afterStopId"], &passage["beforeStopId"]),
        (&json!("tec:B"), &json!("tec:D"))
    );

    let id = detour["id"].as_str().unwrap();
    assert_eq!(road.get(&format!("/{id}")).await["id"], id);
    road.bench.get("/v1/detours/none").await.expect(404);
    road.bench.get("/v1/detours?bbox=1,2").await.expect(400);

    road.drive(58, 98);
    let detour = road.get("").await["detours"][0].clone();
    assert_eq!((&detour["state"], &detour["vehicles"]), (&json!("active"), &json!(6)));
    assert_eq!((&detour["confidence"], &detour["id"]), (&json!("high"), &json!(id)));
    road.drive(98, 108);
    assert_eq!(road.get("").await["detours"][0]["state"], "ending");
    road.drive(108, 118);
    let over = road.get("").await["detours"][0].clone();
    assert_eq!((&over["state"], &over["stops"]), (&json!("over"), &json!([])));
    assert!(over["ended"].as_i64().unwrap() > over["since"].as_i64().unwrap());
    assert_eq!(road.get("?trips=tec:120-B").await["detours"], json!([]));
    road.drive(118, 160);
    assert_eq!(road.get("").await["detours"], json!([]), "told for a while only");
}

#[tokio::test]
async fn the_path_is_the_street_really_taken() {
    let mut road = Road::new();
    (3..8).for_each(|n| _ = road.way.insert(n, &AROUND));
    road.drive(0, 88);
    let shown = road.bench.app.detours.shown();
    let way = &shown.detours[0].ways[0];
    let north = way.path.iter().map(|p| p.lat).max().unwrap();
    assert!((north - 5_000_300).abs() < 12, "{:?}", way.path);
    let near = |lat: f64, lon: f64| {
        let corner = Point5::from_degrees(lat, lon);
        let gap = |p: &Point5| f64::from((p.lat - corner.lat).pow(2) + (p.lon - corner.lon).pow(2));
        way.path.iter().map(gap).fold(f64::INFINITY, f64::min).sqrt()
    };
    // Corners are cut, by less than a block.
    assert!(near(50.003, 4.0135) < 90.0 && near(50.003, 4.0265) < 90.0, "{:?}", way.path);
    assert!(way.skipped.iter().all(|p| p.lat == 5_000_000));
}

#[tokio::test]
async fn one_or_two_lost_buses_are_not_a_detour() {
    let mut road = Road::new();
    road.way.insert(3, &AROUND);
    road.way.insert(5, &AROUND);
    road.way.insert(6, &AROUND);
    road.drive(0, 120);
    assert_eq!(road.get("").await["detours"], json!([]));
}

#[tokio::test]
async fn a_shape_that_nobody_ever_followed_is_not_a_detour() {
    let mut road = Road::new();
    (0..48).for_each(|n| _ = road.way.insert(n, &AROUND));
    road.drive(0, 120);
    assert_eq!(road.get("").await["detours"], json!([]));
}

#[tokio::test]
async fn silence_is_not_a_return_to_normal() {
    let mut road = Road::new();
    (43..48).for_each(|n| _ = road.way.insert(n, &AROUND));
    road.drive(400, 480);
    assert_eq!(road.get("").await["detours"][0]["state"], "active");
    road.drive(600, 602);
    let detour = road.get("").await["detours"][0].clone();
    assert_eq!((&detour["state"], &detour["ended"]), (&json!("unknown"), &Value::Null));
    assert_eq!(road.get("?stops=tec:C").await["detours"], json!([]), "nothing is claimed");
}

#[tokio::test]
async fn detours_and_habits_survive_a_restart() {
    let mut road = Road::new();
    (3..9).for_each(|n| _ = road.way.insert(n, &AROUND));
    road.drive(0, 60);
    let before = road.bench.app.detours.shown();
    assert_eq!(before.detours.len(), 1);
    road.bench.app.detours.flush(service_origin(DAY) + 9 * HOUR, true).unwrap();

    let dir = road.bench.app.config.recorded_dir().join("detours");
    let saved = std::fs::read_to_string(dir.join("current.json")).unwrap();
    assert!(!saved.contains("-B"), "no trip is written: {saved}");
    let habits = std::fs::metadata(dir.join("habits.zst")).unwrap().len();
    assert!(habits > 20, "{habits}");
    road.restarted = Some(Detours::open(&dir, false).unwrap());
    road.drive(60, 61);
    let after = road.restarted.as_ref().unwrap().shown();
    assert_eq!((&after.detours[0].id, after.tag), (&before.detours[0].id, before.tag));
    road.drive(61, 126);
    let over = road.restarted.as_ref().unwrap().shown();
    assert_eq!(over.detours[0].state.name(), "over");
}

#[tokio::test]
async fn a_made_up_detour_only_exists_in_a_replay() {
    let mut road = Road::new();
    (3..9).for_each(|n| _ = road.way.insert(n, &AROUND));
    road.drive(0, 60);
    let dir = road.bench.app.config.recorded_dir().join("detours");
    let file = dir.join("current.json");
    let saved = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, saved.replace("\"demo\":false", "\"demo\":true")).unwrap();
    for (is_demo, count) in [(false, 0), (true, 1)] {
        road.restarted = Some(Detours::open(&dir, is_demo).unwrap());
        // It stays, whatever the real vehicles do.
        road.drive(130, 131);
        let shown = road.restarted.as_ref().unwrap().shown();
        assert_eq!(shown.detours.len(), count);
        assert!(shown.detours.iter().all(|d| d.is_demo));
    }
}

#[tokio::test]
async fn an_answer_is_sent_once_for_each_version() {
    let mut road = Road::new();
    (3..9).for_each(|n| _ = road.way.insert(n, &AROUND));
    road.drive(0, 60);
    let first = road.bench.get("/v1/detours").await;
    let tag = first.headers["etag"].to_str().unwrap().to_owned();
    let ask = || axum::http::Request::get("/v1/detours").header("if-none-match", &tag);
    let again = road.bench.send(ask().body(axum::body::Body::empty()).unwrap()).await;
    assert_eq!(again.status, 304);
    road.drive(60, 70);
    let later = road.bench.send(ask().body(axum::body::Body::empty()).unwrap()).await;
    assert_eq!(later.status, 200);
}
