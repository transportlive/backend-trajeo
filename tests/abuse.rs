//! What someone could do against the service or its users, second part: limits by
//! address, anonymity of the figures, damaged files. The findings are in
//! `docs/security/audit-2.md`; N1, N2, N3 and N7 are proven on the real server.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::body::Body;
use axum::http::{Method, Request, header};
use bus_backend::core::clock::{Clock, real_now};
use bus_backend::core::time::{Day, local_time_on, parse_iso_date, service_origin};
use bus_backend::modules::accounts::model::{Kind, User};
use bus_backend::modules::addresses::build::from_csv;
use bus_backend::modules::history::block::{Frame, Point};
use bus_backend::modules::photos::model::{Notice, Photo, PhotoStatus};
use bus_backend::modules::statistics::Stats;
use bus_backend::modules::statistics::model::{Measure, Quarter};
use bus_backend::modules::vehicles::frame::UNKNOWN_BYTE;
use bus_backend::testing::DAY;
use common::{Answer, Bench, now, passphrase};
use serde_json::{Value, json};

const STRICT: [(&str, &str); 2] = [("TRUSTED_PROXIES", "1"), ("RATE_FACTOR", "1")];

async fn post_from(bench: &Bench, address: &str, path: &str, body: &Value) -> Answer {
    let request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-forwarded-for", address)
        .body(Body::from(body.to_string()));
    bench.send(request.unwrap()).await
}

/// The n-th network (/64) of one site (/48).
fn network(n: usize) -> String {
    format!("2001:db8:50:{n:x}::1")
}

fn zone(lat: f64, from: i64, to: i64) -> Value {
    json!({"center": {"lat": lat, "lon": 4.01}, "radiusMeters": 300, "from": from, "to": to})
}

#[tokio::test]
async fn one_site_has_a_limit_of_its_own() {
    let bench = Bench::with(&STRICT, Clock::Fixed(now())).populate();
    let login = json!({"email": "nobody@example.org", "password": passphrase("guess")});
    let plan = json!({"from": {"lat": 50.0, "lon": 4.0}, "to": {"lat": 50.0, "lon": 4.03}});
    for (path, body) in [
        ("/v1/auth/login", login),
        ("/v1/history/zone", zone(50.0, now() - 7_200, now())),
        ("/v1/plan", plan),
        ("/v1/geocode", json!({"query": "parc"})),
        ("/v1/history/zone/frames", zone(50.0, now() - 60, now())),
    ] {
        let mut refused = 0;
        for n in 0..260 {
            let answer = post_from(&bench, &network(n), path, &body).await;
            refused += usize::from(answer.status == 429);
        }
        assert!(refused > 0, "{path}: 260 networks of one /48 were never slowed down");
        let other = post_from(&bench, "2001:db8:51::1", path, &body).await;
        assert_ne!(other.status, 429, "{path}: the neighbour is not concerned");
    }
}

/// F6: more than a hundred failures, from many networks, slow the owner down on
/// a new device but do not shut the door.
#[tokio::test]
async fn failures_from_everywhere_do_not_lock_an_account() {
    let bench = Bench::with(&STRICT, Clock::Fixed(now()));
    bench.register("anna").await;
    let body = |password: String| json!({"email": "anna@example.org", "password": password});
    let wrong = body(passphrase("guess"));
    for n in 0..101 {
        let from = format!("2001:db8:{:x}::1", 0x100 + n / 5);
        post_from(&bench, &from, "/v1/auth/login", &wrong).await;
    }
    let right = body(passphrase("anna"));
    post_from(&bench, "81.240.7.7", "/v1/auth/login", &right).await.expect(200);
}

#[tokio::test]
async fn one_address_does_not_take_every_dashboard() {
    let bench = Bench::with(&STRICT, Clock::Fixed(now()));
    fill_history(&bench, DAY - 2..=DAY - 1, 1);
    let bench = bench.populate();
    let mut last = 0;
    for name in ["anna", "ben", "carl", "dora"] {
        let token = bench.token(name).await;
        let mut widgets = Vec::new();
        for i in 0..10 {
            let lat = 50.0 + f64::from(i) / 10.0 + f64::from(name.as_bytes()[0]) / 1_000.0;
            let area =
                json!({"name": "z", "center": {"lat": lat, "lon": 4.0}, "radiusMeters": 5000});
            let id = bench.post_as(&token, "/v1/me/zones", area).await.expect(201)["id"].clone();
            let id = json!({"zoneId": id});
            widgets.push(json!({"id": i.to_string(), "type": "zoneActivity", "params": id}));
        }
        let board = json!({"widgets": widgets});
        bench.call(Method::PUT, "/v1/me/dashboard", Some(&token), Some(board)).await.expect(200);
        for period in ["7d", "30d"] {
            let path = format!("/v1/me/dashboard/data?period={period}");
            last = bench.get_as(&token, &path).await.status.as_u16();
        }
    }
    assert_eq!(last, 429, "80 different zones for one address, with free accounts");
}

/// Buses of R1 that go through B one minute apart, from 07:00, on each day.
fn fill_history(bench: &Bench, days: std::ops::RangeInclusive<Day>, buses: u32) {
    for day in days {
        let start = service_origin(day) + 7 * 3_600;
        let frame = |step: i64| Frame {
            time: (start + step * 30) as u32,
            points: (0..buses)
                .map(|bus| Point {
                    vehicle: 7 + bus,
                    lat5: 5_000_000,
                    lon5: 400_000 + (step as i32 - 2 * bus as i32) * 100,
                    time: 0,
                    delay: 60 * bus as i16,
                    bearing: UNKNOWN_BYTE,
                    flags: 0,
                })
                .collect(),
        };
        let routes = (0..buses).map(|bus| (7 + bus, "tec:R1".to_owned())).collect();
        bench.app.history.import(start, (0..30).map(frame).collect(), routes).unwrap();
    }
    bench.app.history.index(0).unwrap();
}

#[tokio::test]
async fn a_single_bus_is_not_described() {
    let bench = Bench::new();
    fill_history(&bench, DAY - 1..=DAY - 1, 1);
    let from = local_time_on(DAY - 1, 7);
    let answer = bench.post("/v1/history/zone", zone(50.0, from, from + 600)).await.expect(200);
    assert_eq!(answer["passages"], Value::Null, "one bus passed: {answer}");
    assert_eq!(answer["routes"], json!([]));
    for row in answer["vehiclesPerHour"].as_array().unwrap() {
        assert_eq!((&row["count"], &row["medianDelay"]), (&Value::Null, &Value::Null));
    }
    for row in answer["days"].as_array().unwrap() {
        assert_eq!((&row["passages"], &row["medianDelay"]), (&Value::Null, &Value::Null));
    }
}

/// The attack of the audit: two questions that differ by one passage.
#[tokio::test]
async fn two_close_questions_have_the_same_answer() {
    let bench = Bench::new();
    fill_history(&bench, DAY - 1..=DAY - 1, 7);
    let from = local_time_on(DAY - 1, 7);
    let ask = async |body: Value| bench.post("/v1/history/zone", body).await.expect(200);
    let whole = ask(zone(50.0, from, from + 900)).await;
    // The last bus enters around 07:13; the zone moves by 60 m, or grows.
    for (lat, to) in [(50.0, from + 720), (50.0, from + 600), (50.0005, from + 900)] {
        assert_eq!(ask(zone(lat, from, to)).await, whole);
    }
    assert_eq!(whole["passages"], 5, "seven, to the nearest five");
    let share = whole["routes"][0]["onTimeShare"].as_f64().unwrap();
    assert!((share * 20.0 - (share * 20.0).round()).abs() < 1e-9, "{share}");
    // What was really counted, for the map.
    let zone = &whole["zone"];
    assert_eq!((zone["radiusMeters"].as_u64(), &zone["from"]), (Some(250), &json!(from)));
    assert_eq!(zone["to"], from + 3_600);
    let lat = zone["center"]["lat"].as_f64().unwrap();
    assert!((lat - 50.0).abs() < 0.00126, "{lat}");
}

#[tokio::test]
async fn the_film_can_be_turned_off_without_the_statistics() {
    for (film, replay, circle) in [("all", 200, 200), ("general", 200, 404), ("none", 404, 404)] {
        let bench = Bench::with(&[("HISTORY_FILM", film)], Clock::Fixed(now()));
        fill_history(&bench, DAY - 1..=DAY - 1, 7);
        let from = local_time_on(DAY - 1, 7);
        assert_eq!(bench.get("/v1/history/range").await.expect(200)["film"], film);
        let path = format!("/v1/history?from={from}&to={}", from + 600);
        assert_eq!(bench.get(&path).await.status.as_u16(), replay, "replay, {film}");
        let body = zone(50.0, from, from + 600);
        let answer = bench.post("/v1/history/zone/frames", body.clone()).await;
        assert_eq!(answer.status.as_u16(), circle, "circle, {film}");
        assert_eq!(bench.post("/v1/history/zone", body).await.expect(200)["passages"], 5);
    }
}

#[tokio::test]
async fn a_body_needs_someone_who_is_there() {
    let bench = Bench::populated();
    let handle = bench.handle("tec:1-A").await;
    let told = async |device: &str, place: Value| {
        let mut body = json!({"vehicleHandle": handle, "body": "articulated"});
        body.as_object_mut().unwrap().extend(place.as_object().unwrap().clone());
        let request = Request::post("/v1/reports/body")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-device-id", format!("3f0c7b52-0000-4000-8000-{device}"))
            .body(Body::from(body.to_string()));
        bench.send(request.unwrap()).await.expect(200)["body"].clone()
    };
    let unknown = json!({"value": "unknown", "reports": 0});
    assert_eq!(told("000000000001", json!({})).await, unknown, "neither account nor position");
    let near = json!({"lat": 50.0, "lon": 4.014});
    assert_eq!(told("000000000002", near).await["value"], "articulated");
}

#[tokio::test]
async fn only_checked_reports_enter_the_statistics() {
    let settings = [("FEED_MODE", "live"), ("BMC_PARTNER_KEY", "test-value")];
    let bench = Bench::populated_with(&settings);
    let handle = bench.handle("tec:1-A").await;
    let (anna, ben) = (bench.token("anna").await, bench.token("ben").await);
    let path = "/v1/reports/crowding";
    let far = json!({"vehicleHandle": handle, "level": 3});
    bench.post_as(&anna, path, far).await.expect(200);
    let near = json!({"vehicleHandle": handle, "level": 1, "lat": 50.0, "lon": 4.014});
    bench.post_as(&ben, path, near).await.expect(200);
    bench.app.stats.flush().unwrap();
    let hours = bench.app.stats.hours(DAY).unwrap();
    assert_eq!(hours.route("tec:R1").unwrap()[&8].1, [1, 0, 0]);
}

/// After a month or two, nothing tells what happened to one bus on one day.
#[test]
fn counters_of_a_single_passage_do_not_last() {
    let dir = tempfile::tempdir().unwrap();
    let stats = Stats::open(dir.path(), 0).unwrap();
    let today = parse_iso_date("2026-12-23").unwrap();
    let measure = |stop: &str, delay| Measure {
        stop: stop.into(),
        route: "tec:R1".into(),
        minute: 482,
        delay: Some(delay),
        main: stop == "tec:B",
    };
    // One bus a day through B at 8, and one, once, through C at 22.
    let mut quarters: Vec<(i64, Quarter)> = (today - 80..=today)
        .map(|day| {
            let quarter =
                Quarter { steps: 7, measures: vec![measure("tec:B", 60)], ..<_>::default() };
            (local_time_on(day, 8), quarter)
        })
        .collect();
    let rare = Quarter { steps: 7, measures: vec![measure("tec:C", 900)], ..<_>::default() };
    quarters.push((local_time_on(today - 75, 22), rare));
    stats.write(&quarters).unwrap();
    stats.purge(today, 30).unwrap();
    let ids = ["tec:B".to_owned(), "tec:C".to_owned()];
    for day in today - 80..=today - 62 {
        let hours = stats.hours(day).unwrap();
        assert!(hours.stops(&ids).unwrap().is_empty(), "a single passage {} days ago", today - day);
        assert!(hours.route("tec:R1").unwrap().is_empty());
    }
    let recent = stats.hours(today - 10).unwrap();
    assert_eq!(recent.stops(&ids).unwrap().len(), 1, "the last month is whole");
}

const HEAD: &str = "EPSG:4326_lat,EPSG:4326_lon,house_number,municipality_name_de,\
municipality_name_fr,municipality_name_nl,postcode,postname_fr,street_id,streetname_de,\
streetname_fr,streetname_nl,status\n";

/// The checksum is right, but the names of the streets are out of the file.
#[tokio::test]
async fn an_index_that_does_not_hold_together_is_not_adopted() {
    let bench = Bench::populated();
    let path = bench.dir.path().join("addresses.idx");
    let row = "50.46,4.86,12,,Namur,,5000,Namur,1,,Rue de Fer,,current\n";
    from_csv(format!("{HEAD}{row}").as_bytes(), &path).unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    let lengths: Vec<usize> = (0..8)
        .map(|i| u64::from_le_bytes(bytes[16 + 8 * i..][..8].try_into().unwrap()) as usize)
        .collect();
    let streets = 96 + lengths[0] + lengths[1];
    for at in (streets..streets + lengths[2]).step_by(40) {
        bytes[at..at + 4].copy_from_slice(&0x7fff_ffffu32.to_le_bytes());
    }
    let memory = 96 + lengths.iter().sum::<usize>();
    let sum = bytes[96..memory]
        .iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    bytes[8..16].copy_from_slice(&sum.to_le_bytes());
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let answer = bench.post("/v1/geocode", json!({"query": "rue de fer 12"})).await;
    assert_eq!((answer.status.as_u16(), answer.code().as_str()), (503, "unavailable"));
}

#[test]
fn a_field_without_end_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let row = "50.46,4.86,12,,Namur,,5000,Namur,1,,Rue de Fer,,current\n";
    let long = format!("{HEAD}{row}50.46,4.86,12,,\"{}", "x".repeat(9 << 20));
    assert!(from_csv(long.as_bytes(), &dir.path().join("a.idx")).is_err());
    // Distinct names cannot fill the memory either.
    let many = (0..60_000).map(|i| {
        format!("50.46,4.86,12,,Namur,,5000,Namur,{i},,{i}{},,current\n", "y".repeat(3_000))
    });
    let input = std::iter::once(HEAD.to_owned()).chain(many).collect::<String>();
    assert!(from_csv(input.as_bytes(), &dir.path().join("b.idx")).is_err());
}

#[tokio::test]
async fn names_of_the_register_are_cleaned() {
    let bench = Bench::populated();
    let row = "50.62,5.60,12,Lüttich,Liège,Luik,4020,Liège_,1,,Avenue Reine Elisabeth,,current\n";
    let path = bench.dir.path().join("addresses.idx");
    from_csv(format!("{HEAD}{row}").as_bytes(), &path).unwrap();
    for query in ["avenue reine elisabeth 4020", "avenue reine elisabeth 12 4020", "liege"] {
        let found = bench.post("/v1/geocode", json!({"query": query})).await.expect(200);
        let label = found["items"][0]["label"].as_str().unwrap();
        assert!(label.contains("Liège") && !label.contains('_'), "{label}");
    }
}

/// F13: three false "someone can be seen" from one address, then a real one.
#[tokio::test]
async fn every_network_is_heard_first() {
    let bench = Bench::new();
    let shown = bench
        .app
        .store(|s: &bus_backend::core::database::Database| {
            let time = real_now();
            let user = User {
                id: "u".into(),
                email: "a@example.org".into(),
                password: String::new(),
                display_name: "a".into(),
                moderator: false,
                kind: Kind::User,
                suspended_at: None,
                created_at: time,
                terms_version: String::new(),
                terms_accepted_at: time,
                gamification: false,
                trust: 1.0,
                language: bus_backend::modules::mail::model::Language::Fr,
                verified_at: None,
                session: None,
            };
            s.create_user(&user, 0, true)?;
            s.add_photo(&Photo {
                id: "p".into(),
                user_id: "u".into(),
                credit: "a".into(),
                route_id: "tec:R1".into(),
                vehicle_model: None,
                status: PhotoStatus::Pending,
                reason: None,
                license_version: String::new(),
                license_accepted_at: time,
                open_data: false,
                created_at: time,
            })?;
            for (id, network, at) in [("1", 1, 0), ("2", 1, 1), ("3", 1, 2), ("real", 2, 3)] {
                s.add_notice(&Notice {
                    id: id.into(),
                    photo_id: "p".into(),
                    reason: "person".into(),
                    explanation: String::new(),
                    contact_name: None,
                    contact_email: None,
                    received_at: time + at,
                    decision: None,
                    decision_reason: None,
                    decided_at: None,
                    urgent: true,
                    network: Some(vec![network; 16]),
                })?;
            }
            let list = s.open_notices(0, 10)?;
            Ok(list.into_iter().map(|n| n.notice.id).collect::<Vec<_>>())
        })
        .await
        .unwrap();
    assert_eq!(shown.len(), 3);
    assert!(shown.contains(&"real".to_owned()), "{shown:?}");
}
