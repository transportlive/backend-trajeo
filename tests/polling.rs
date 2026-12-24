//! The live poller against a local imitation of the operator's API.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use axum::body::Body;
use bus_backend::core::clock::Clock;
use bus_backend::core::time::{format_day, local_day, service_origin};
use bus_backend::testing::DAY;
use common::{Bench, now};
use serde_json::json;
use tokio::time::timeout;

/// The live poller against a local imitation of the operator's API.
#[tokio::test]
async fn poller_reads_feeds_and_sends_the_key() {
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    let time = bus_backend::core::clock::real_now();
    let stamp = json!({"low": time, "high": 0, "unsigned": true});
    let vehicles = json!({"header": {"timestamp": stamp}, "entity": [{"id": "1", "vehicle": {
        "trip": {"tripId": "gt:tec:1-A", "routeId": "gr:tec:R1", "startDate": start_date(time)},
        "position": {"latitude": 50.0, "longitude": 4.014, "bearing": 90, "speed": 30},
        "timestamp": stamp, "vehicle": {"id": "physical-42"},
    }}]})
    .to_string();
    let answer = |axum::extract::Path(feed): axum::extract::Path<String>, headers: HeaderMap| async move {
        if headers.get("bmc-partner-key").is_none_or(|k| k != "local-test") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        match feed.as_str() {
            "vehicle-position" => vehicles.into_response(),
            "trip-update" => {
                (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "120")]).into_response()
            }
            _ => "not json".into_response(),
        }
    };
    let upstream =
        axum::Router::new().route("/gtfs/feed/tec/rt/{feed}", axum::routing::get(answer));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, upstream).await });

    let settings =
        [("FEED_MODE", "live"), ("BMC_PARTNER_KEY", "local-test"), ("UPSTREAM_URL", url.as_str())];
    let Bench { app, engine, dir, .. } = Bench::with(&settings, Clock::Real);
    let mut refreshed = app.refreshed.subscribe();
    let poller = tokio::spawn(bus_backend::carriers::polling::run(app.clone(), engine));
    // A quota error and a broken feed do not stop the positions.
    timeout(Duration::from_secs(10), refreshed.changed()).await.unwrap().unwrap();
    let state = app.state();
    assert_eq!(state.vehicles.len(), 1);
    assert_eq!(state.vehicles[0].trip_id, "tec:1-A");
    poller.abort();
    drop(dir);
}

/// An operator whose answers can be changed during the test.
#[derive(Clone, Default)]
struct Operator(std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, Reply>>>);

#[derive(Clone)]
enum Reply {
    Body(String),
    Status(u16),
    /// The headers come, then nothing.
    Hangs,
}

impl Operator {
    fn set(&self, feed: &str, reply: Reply) {
        self.0.lock().unwrap().insert(feed.into(), reply);
    }

    async fn listen(&self) -> String {
        use axum::http::StatusCode;
        use axum::response::IntoResponse;
        let operator = self.clone();
        let answer = move |axum::extract::Path(feed): axum::extract::Path<String>| async move {
            let reply = operator.0.lock().unwrap().get(&feed).cloned();
            match reply {
                Some(Reply::Body(body)) => body.into_response(),
                Some(Reply::Status(code)) => {
                    (StatusCode::from_u16(code).unwrap(), [("retry-after", "600")]).into_response()
                }
                Some(Reply::Hangs) => {
                    Body::from_stream(futures_util::stream::pending::<Result<&str, axum::Error>>())
                        .into_response()
                }
                None => StatusCode::NOT_FOUND.into_response(),
            }
        };
        let routes =
            axum::Router::new().route("/gtfs/feed/tec/rt/{feed}", axum::routing::get(answer));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, routes).await });
        url
    }
}

fn start_date(time: i64) -> String {
    format_day(local_day(time)).replace('-', "")
}

fn one_bus(time: i64) -> Reply {
    Reply::Body(
        json!({"header": {"timestamp": time}, "entity": [{"id": "1", "vehicle": {
            "trip": {"tripId": "gt:tec:1-A", "routeId": "gr:tec:R1", "startDate": start_date(time)},
            "position": {"latitude": 50.0, "longitude": 4.014}, "timestamp": time}}]})
        .to_string(),
    )
}

/// A poller that lives 50 times faster than in production.
async fn fast_poller(
    operator: &Operator,
) -> (std::sync::Arc<bus_backend::app::App>, tempfile::TempDir) {
    fast_poller_with(operator, &[("BMC_PARTNER_KEY", "local-test")]).await
}

async fn fast_poller_with(
    operator: &Operator,
    more: &[(&str, &str)],
) -> (std::sync::Arc<bus_backend::app::App>, tempfile::TempDir) {
    let url = operator.listen().await;
    let settings = [&[("FEED_MODE", "live"), ("UPSTREAM_URL", url.as_str())], more].concat();
    let Bench { app, engine, dir, .. } = Bench::with(&settings, Clock::Real);
    tokio::spawn(bus_backend::carriers::polling::run_at(
        app.clone(),
        engine,
        Duration::from_millis(20),
    ));
    (app, dir)
}

async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..400 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened: {what}");
}

#[tokio::test]
async fn buses_disappear_while_the_operator_refuses_to_answer() {
    let operator = Operator::default();
    // Positions that reach the age limit two seconds from now.
    let time = bus_backend::core::clock::real_now()
        - bus_backend::modules::vehicles::model::DROP_AFTER
        + 2;
    operator.set("vehicle-position", one_bus(time));
    let (app, _dir) = fast_poller(&operator).await;
    eventually("a first bus", || app.state().vehicles.len() == 1).await;
    // "Come back in ten minutes."
    operator.set("vehicle-position", Reply::Status(429));
    eventually("the old bus leaves the map", || app.state().vehicles.is_empty()).await;
}

#[tokio::test]
async fn a_feed_that_hangs_does_not_stop_the_others() {
    let operator = Operator::default();
    operator.set("trip-update", Reply::Hangs);
    operator.set("vehicle-position", one_bus(bus_backend::core::clock::real_now()));
    let (app, _dir) = fast_poller(&operator).await;
    eventually("positions", || app.state().vehicles.len() == 1).await;
}

#[tokio::test]
async fn an_error_page_with_status_200_does_not_empty_the_map() {
    let operator = Operator::default();
    operator.set("vehicle-position", one_bus(bus_backend::core::clock::real_now()));
    let (app, _dir) = fast_poller(&operator).await;
    eventually("a first bus", || app.state().vehicles.len() == 1).await;
    for body in [r#"{"statusCode":500,"message":"Internal server error"}"#, "{}"] {
        operator.set("vehicle-position", Reply::Body(body.into()));
        let seen = app.state().generation;
        eventually("some more polls", || app.state().generation > seen + 2).await;
        assert_eq!(app.state().vehicles.len(), 1, "{body}");
    }
    // Neither does an old copy kept by a cache.
    let Reply::Body(old) = one_bus(bus_backend::core::clock::real_now() - 3_600) else {
        unreachable!()
    };
    operator.set("vehicle-position", Reply::Body(old));
    let seen = app.state().generation;
    eventually("some more polls", || app.state().generation > seen + 2).await;
    assert_eq!(app.state().vehicles.len(), 1);
}

#[tokio::test]
async fn a_bus_no_longer_followed_does_not_leave_now_forever() {
    use bus_backend::carriers::model::{Observation, RawTripUpdate};
    let mut bench = Bench::new();
    // Seen one minute early at the first stop, then nothing: it left B at 08:01.
    bench.engine.set_updates(
        "tec",
        now(),
        vec![RawTripUpdate {
            trip_id: "tec:1-A".into(),
            day: bus_backend::testing::DAY,
            cancelled: false,
            observations: vec![Observation { sequence: 1, delay: -60, time: now() - 200 }],
            skipped: vec![],
            ..RawTripUpdate::default()
        }],
    );
    bench.engine.set_vehicles("tec", now(), vec![]);
    let state = bench.engine.refresh(now());
    bench.app.publish(state);
    let at = |stop: &'static str| {
        let bench = &bench;
        async move {
            let list = bench.get(&format!("/v1/stops/{stop}/departures")).await.expect(200);
            list["items"].as_array().unwrap().iter().any(|d| {
                d["tripId"] == "tec:1-A" && d["scheduled"].as_i64().unwrap() < now() + 3_600
            })
        }
    };
    assert!(!at("tec:B").await);
    assert!(at("tec:C").await, "still ahead");
}

#[tokio::test]
async fn a_skipped_stop_keeps_its_scheduled_place_in_the_list() {
    use bus_backend::carriers::model::{Observation, RawTripUpdate};
    let mut bench = Bench::new();
    let late = |trip: &str, delay, skipped| RawTripUpdate {
        trip_id: trip.into(),
        day: bus_backend::testing::DAY,
        cancelled: false,
        observations: vec![Observation { sequence: 1, delay, time: now() }],
        skipped,
        ..RawTripUpdate::default()
    };
    // At B: 2-A, 20 min late, does not stop (08:32); 1-A comes at 08:42.
    bench.engine.set_updates(
        "tec",
        now(),
        vec![late("tec:2-A", 1_200, vec![2]), late("tec:1-A", 2_400, vec![])],
    );
    bench.engine.set_vehicles("tec", now(), vec![]);
    let state = bench.engine.refresh(now());
    bench.app.publish(state);
    let list = bench.get("/v1/stops/tec:B/departures").await.expect(200);
    let items = list["items"].as_array().unwrap();
    let trips: Vec<_> = items.iter().map(|d| (&d["tripId"], &d["cancelled"])).take(2).collect();
    assert_eq!(trips, [(&json!("tec:2-A"), &json!(true)), (&json!("tec:1-A"), &json!(false))]);
}

/// Trip 1-N leaves at 25:00: on Thursday at 01:00, on the service day before.
#[tokio::test]
async fn a_bus_after_midnight_is_followed() {
    let time = service_origin(DAY) + 25 * 3_600 + 6 * 60;
    let mut bench = Bench::with(&[], bus_backend::core::clock::Clock::Fixed(time));
    // Three minutes late between B and C.
    bench.engine.set_vehicles(
        "tec",
        time,
        vec![common::bus("tec:1-N", "tec:R1", 50.0, 4.015, time)],
    );
    let state = bench.engine.refresh(time);
    bench.app.publish(state);
    let vehicle = bench.handle("tec:1-N").await;
    let detail = bench.get(&format!("/v1/vehicles/{vehicle}")).await.expect(200);
    assert_eq!(detail["delay"], 180, "{detail}");
    let list = bench.get("/v1/stops/tec:C/departures").await.expect(200);
    let night =
        list["items"].as_array().unwrap().iter().find(|d| d["tripId"] == "tec:1-N").unwrap();
    let scheduled = service_origin(DAY) + 25 * 3_600 + 4 * 60;
    assert_eq!((&night["scheduled"], &night["live"]), (&json!(scheduled), &json!(true)));
    assert_eq!(night["expected"], scheduled + 180);
}

/// A damaged archive was downloaded again every hour, 47 MB each time.
#[tokio::test]
async fn a_damaged_timetable_is_downloaded_once() {
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let counts = std::sync::Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
    let seen = counts.clone();
    let answer = move |headers: HeaderMap| async move {
        let known = headers.get("if-none-match").and_then(|v| v.to_str().ok());
        if known.is_some_and(|v| v.contains("\"bad\"")) {
            seen.1.fetch_add(1, Ordering::SeqCst);
            return StatusCode::NOT_MODIFIED.into_response();
        }
        seen.0.fetch_add(1, Ordering::SeqCst);
        ([("etag", "\"bad\"")], "not an archive").into_response()
    };
    let upstream = axum::Router::new().route("/gtfs/feed/tec/static", axum::routing::get(answer));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, upstream).await });
    let settings =
        [("FEED_MODE", "live"), ("BMC_PARTNER_KEY", "local-test"), ("UPSTREAM_URL", url.as_str())];
    let Bench { app, engine, dir, .. } = Bench::with(&settings, Clock::Real);
    let version = app.state().timetable.version.clone();
    // Each poller asks once at its start, like the hourly check.
    let poller = tokio::spawn(bus_backend::carriers::polling::run(app.clone(), engine));
    let note = dir.path().join("update/tec/static.rejected");
    eventually("the archive is refused", || note.is_file()).await;
    poller.abort();
    let engine = bus_backend::modules::vehicles::engine::Engine::new(
        app.state().timetable.clone(),
        std::sync::Arc::default(),
        &app.carriers,
    );
    let poller = tokio::spawn(bus_backend::carriers::polling::run(app.clone(), engine));
    eventually("a second check", || counts.1.load(Ordering::SeqCst) == 1).await;
    poller.abort();
    assert_eq!(counts.0.load(Ordering::SeqCst), 1, "one download");
    assert_eq!(app.state().timetable.version, version, "the old timetable stays");
}

/// Counts the requests for each feed, with the key that came with them.
async fn counting(status: u16) -> (String, std::sync::Arc<std::sync::Mutex<Vec<(String, bool)>>>) {
    let seen: std::sync::Arc<std::sync::Mutex<Vec<(String, bool)>>> = Default::default();
    let log = seen.clone();
    let answer = move |uri: axum::http::Uri, headers: axum::http::HeaderMap| async move {
        let has_key = headers.contains_key("bmc-partner-key");
        log.lock().unwrap().push((uri.path().to_owned(), has_key));
        axum::http::StatusCode::from_u16(status).unwrap()
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let routes = axum::Router::new().fallback(answer);
    tokio::spawn(async move { axum::serve(listener, routes).await });
    (url, seen)
}

/// Ten minutes of the poller: the timetable is asked once, the feeds only when
/// somebody looks.
#[tokio::test]
async fn without_a_key_nothing_is_asked_until_somebody_looks() {
    let operator = Operator::default();
    operator.set("vehicle-position", one_bus(bus_backend::core::clock::real_now()));
    let (app, _dir) = fast_poller_with(&operator, &[]).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(app.state().vehicles.is_empty() && app.pulse.is_on_demand());
    // The look itself wakes the poller.
    app.pulse.look_at("tec", bus_backend::core::clock::real_now());
    eventually("the bus of a visit", || app.state().vehicles.len() == 1).await;
}

#[tokio::test]
async fn the_key_is_sent_only_when_there_is_one_and_a_refusal_is_not_a_loop() {
    for (key, status) in [("", 200), ("", 401), ("local-test", 401), ("local-test", 403)] {
        let (url, seen) = counting(status).await;
        let more = [
            ("FEED_MODE", "live"),
            ("UPSTREAM_URL", url.as_str()),
            ("BMC_PARTNER_KEY", key),
            ("LIVE_REFRESH_SECONDS", "1"),
            ("DAILY_REQUESTS", "100000"),
        ];
        let Bench { app, engine, dir, .. } = Bench::with(&more, Clock::Real);
        app.pulse.look_at("tec", bus_backend::core::clock::real_now());
        let work = bus_backend::carriers::polling::run_at(app, engine, Duration::from_millis(2));
        // Five minutes.
        assert!(timeout(Duration::from_millis(600), work).await.is_err());
        let seen = seen.lock().unwrap();
        assert!(seen.iter().all(|(_, has_key)| *has_key != key.is_empty()), "{key}");
        let positions = seen.iter().filter(|(path, _)| path.contains("vehicle-position")).count();
        if status == 200 {
            assert!(positions >= 1);
        } else {
            assert_eq!(positions, 1, "{status}");
        }
        drop(dir);
    }
}

#[tokio::test]
async fn an_unknown_feed_in_the_settings_stops_the_start() {
    for wrong in ["tec:position=5", "tce:positions=5", "delijn:positions=5"] {
        let settings = [("FEED_MODE", "live"), ("FEED_REFRESH_SECONDS", wrong)];
        let Bench { app, engine, dir, .. } = Bench::with(&settings, Clock::Real);
        let result = bus_backend::carriers::polling::run(app, engine).await;
        assert!(result.unwrap_err().to_string().contains("no feed"), "{wrong}");
        drop(dir);
    }
}

/// The app opens its socket again after 100 seconds of silence.
#[tokio::test]
async fn the_sockets_wake_even_when_no_feed_answers() {
    let (app, _dir) = fast_poller(&Operator::default()).await;
    let mut refreshed = app.refreshed.subscribe();
    let mut last = app.state().generation;
    for _ in 0..5 {
        // 25 seconds.
        timeout(Duration::from_millis(500), refreshed.changed()).await.unwrap().unwrap();
        let generation = app.state().generation;
        assert!(generation > last);
        last = generation;
    }
}
