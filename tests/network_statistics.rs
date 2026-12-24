//! `/v1/statistics/*` over HTTP, and its place in the service.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use bus_backend::core::clock::Clock;
use bus_backend::core::time::{Day, format_day, local_time_on};
use bus_backend::jobs;
use bus_backend::modules::statistics::model::Measure;
use bus_backend::testing::DAY;
use common::*;
use serde_json::{Value, json};

fn trip(route: &str, delay: Option<i32>) -> Measure {
    Measure { stop: String::new(), route: route.into(), minute: 0, delay, main: true }
}

/// Twenty measured trips a day, a third of them late, at noon. The clock of the
/// bench stands still on `DAY`: these days come after it.
fn fill(bench: &Bench, days: std::ops::Range<Day>) {
    let stats = &bench.app.network_statistics;
    stats.learn(&bench.app.state().timetable);
    for day in days {
        let trips: Vec<Measure> =
            (0..20).map(|n| trip("tec:R1", Some(if n % 3 == 0 { 400 } else { 30 }))).collect();
        for now in (local_time_on(day, 6)..local_time_on(day, 22)).step_by(300) {
            let trips = if now == local_time_on(day, 12) { &trips[..] } else { &[] };
            stats.count(now, now, "tec", trips);
        }
        stats.flush(local_time_on(day + 1, 1)).unwrap();
    }
}

#[tokio::test]
async fn the_page_works_before_the_first_day() {
    let bench = Bench::populated();
    let range = bench.get("/v1/statistics/range").await.expect(200);
    assert_eq!((&range["from"], &range["collecting"]), (&Value::Null, &json!(false)));
    let day = format_day(DAY);
    let answer = bench.get(&format!("/v1/statistics/network?period={day}")).await.expect(200);
    assert!(answer["figures"].is_null() && answer["demo"].is_boolean());
    let lines = bench.get(&format!("/v1/statistics/lines?period={day}")).await.expect(200);
    assert_eq!(lines["items"], json!([]));
    assert_eq!(bench.get("/v1/statistics/lines/tec:R1?period=2027").await.code(), "not_found");
}

#[tokio::test]
async fn questions_are_checked() {
    let bench = Bench::populated();
    fill(&bench, DAY + 1..DAY + 4);
    for query in [
        "",
        "?period=yesterday",
        "?period=2027-W54",
        "?period=2027&carrier=nobody",
        "?period=2027&kind=boat",
        "?period=2027&days=sunny",
        "?period=2027&years=0",
        "?period=2027&years=11",
        "?period=%F0%9F%90%9D",
    ] {
        let answer = bench.get(&format!("/v1/statistics/network{query}")).await;
        assert_eq!(
            (answer.status.as_u16(), answer.code().as_str()),
            (400, "bad_request"),
            "{query}"
        );
    }
    for query in ["&order=fast", "&limit=0", "&limit=51", "&limit=-1"] {
        let answer = bench.get(&format!("/v1/statistics/lines?period=2027{query}")).await;
        assert_eq!(answer.status.as_u16(), 400, "{query}");
    }
    // Every carrier in service can be asked for, observed or not.
    let answer = bench.get("/v1/statistics/network?period=2027&carrier=stib").await.expect(200);
    assert!(answer["figures"].is_null());
}

#[tokio::test]
async fn figures_and_their_tag() {
    let bench = Bench::populated();
    fill(&bench, DAY + 1..DAY + 4);
    let path = format!("/v1/statistics/network?period={}&carrier=tec", format_day(DAY + 3));
    let answer = bench.get(&path).await.expect(200);
    let figures = &answer["figures"];
    assert_eq!((&figures["trips"], &figures["onTimeShare"]), (&json!(20), &json!(0.65)));
    assert_eq!((&figures["observedShare"], &figures["cancelled"]), (&json!(0.67), &Value::Null));
    assert_eq!(answer["hours"].as_array().unwrap().len(), 1);
    assert_eq!(answer["hours"][0]["hour"], 12);

    let ask = async |known: Option<&str>| {
        let mut request = Request::get(&path);
        if let Some(tag) = known {
            request = request.header("if-none-match", tag);
        }
        bench.send(request.body(Body::empty()).unwrap()).await
    };
    let first = ask(None).await;
    let tag = first.headers["etag"].to_str().unwrap().to_owned();
    assert_eq!(first.headers["cache-control"], "public, max-age=600", "this month is not over");
    assert_eq!(ask(Some(&tag)).await.status.as_u16(), 304);
    assert_eq!(ask(Some(&format!("\"other\", W/{tag}"))).await.status.as_u16(), 304);
    assert_eq!(ask(Some("\"other\"")).await.status.as_u16(), 200);
    fill(&bench, DAY + 4..DAY + 5);
    assert_eq!(ask(Some(&tag)).await.status.as_u16(), 200, "new figures, new tag");

    let path = format!("/v1/statistics/lines/tec:R1?period={}", format_day(DAY + 3));
    let line = bench.get(&path).await.expect(200);
    assert_eq!(
        (&line["line"]["routeId"], &line["figures"]["trips"]),
        (&json!("tec:R1"), &json!(20))
    );
}

#[tokio::test]
async fn too_many_questions_are_refused() {
    let bench = Bench::populated_with(&[("RATE_FACTOR", "1")]);
    let mut statuses = Vec::new();
    for _ in 0..130 {
        let answer = bench.get("/v1/statistics/network?period=2027").await;
        statuses.push(answer.status.as_u16());
    }
    assert!(statuses[..50].iter().all(|s| *s == 200) && statuses.contains(&429), "{statuses:?}");
}

/// A reading of the feed of delays marks the time as observed, even when nothing
/// has passed; one that repeats an old feed does not.
#[tokio::test]
async fn the_live_poller_feeds_the_statistics() {
    for (age, expected) in [(0, true), (3_600, false)] {
        let time = bus_backend::core::clock::real_now() - age;
        let feed = json!({"header": {"timestamp": time}, "entity": []}).to_string();
        let answer = move || async move { feed };
        let upstream =
            axum::Router::new().route("/gtfs/feed/tec/rt/trip-update", axum::routing::get(answer));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, upstream).await });
        let settings = [
            ("FEED_MODE", "live"),
            ("BMC_PARTNER_KEY", "local-test"),
            ("UPSTREAM_URL", url.as_str()),
        ];
        let Bench { app, engine, dir, .. } = Bench::with(&settings, Clock::Real);
        let shared = app.clone();
        let poller = tokio::spawn(async move {
            let second = Duration::from_millis(20);
            bus_backend::carriers::polling::run_at(shared, engine, second).await
        });
        let mut is_seen = false;
        for _ in 0..if expected { 200 } else { 40 } {
            tokio::time::sleep(Duration::from_millis(20)).await;
            is_seen = app.network_statistics.is_collecting(app.clock.now());
            if is_seen {
                break;
            }
        }
        assert_eq!(is_seen, expected);
        jobs::save_network_statistics(&app).await.unwrap();
        assert!(dir.path().read_dir().unwrap().count() > 0);
        poller.abort();
    }
}

/// Long questions about the past wait for each other, and nobody else for them.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_question_does_not_block_the_riders() {
    let bench = Bench::populated();
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let app = bench.app.clone();
    let long = tokio::spawn(async move { app.statistics_slots.run(move || wait.recv()).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let ask = async {
        bench.get("/v1/stops/tec:B/departures").await.expect(200);
        bench.get("/v1/routes").await.expect(200);
        bench.get("/v1/statistics/range").await.expect(200);
    };
    tokio::time::timeout(Duration::from_secs(3), ask).await.unwrap();
    // The next question is told to come back, not kept for ever.
    let path = format!("/v1/statistics/network?period={}", format_day(DAY));
    assert_eq!(bench.get(&path).await.status.as_u16(), 503);
    done.send(()).unwrap();
    long.await.unwrap().unwrap().unwrap();
}
