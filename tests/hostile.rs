//! Operators that send anything at all, and readers who never read.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use axum::routing::get;
use bus_backend::core::clock::{Clock, real_now};
use bus_backend::core::time::{format_day, local_day};
use bus_backend::testing::fixture;
use common::{Answer, Bench};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

/// Bytes that no compression makes smaller.
fn noise(length: usize) -> Vec<u8> {
    let mut seed = 0x9e37_79b9_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as u8
    };
    (0..length).map(|_| next()).collect()
}

async fn get_from(bench: &Bench, address: &str, path: &str) -> Answer {
    let request = Request::get(path)
        .header("x-forwarded-for", address)
        .header("accept-encoding", "gzip")
        .body(Body::empty());
    bench.send(request.unwrap()).await
}

/// A month of punctuality grows without any attack. One reader of a file larger
/// than the room of all the answers left nothing to anybody else.
#[tokio::test]
async fn slow_downloads_leave_room_for_everyone_else() {
    let bench = Bench::populated_with(&[("TRUSTED_PROXIES", "1")]);
    let folder = bench.app.open_dir();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("punctuality-2026-11.csv.gz"), noise(40 << 20)).unwrap();
    let mut held = Vec::new();
    let mut refused = 0;
    for reader in 0..30 {
        let request = Request::get("/v1/open/datasets/punctuality-2026-11.csv")
            .header("x-forwarded-for", format!("192.0.2.{reader}"))
            .header("accept-encoding", "gzip")
            .body(Body::empty());
        let answer = tokio::time::timeout(
            Duration::from_millis(300),
            bench.router.clone().oneshot(request.unwrap()),
        );
        match answer.await {
            Ok(Ok(answer)) if answer.status() == 200 => {
                let mut body = answer.into_body();
                // One piece, then never again.
                assert!(body.frame().await.unwrap().is_ok());
                held.push(body);
            }
            _ => refused += 1,
        }
    }
    assert!(!held.is_empty() && refused > 0, "{} held, {refused} refused", held.len());
    for path in ["/v1/routes", "/v1/vehicles", "/v1/config", "/v1/alerts", "/v1/open/datasets"] {
        let answer =
            tokio::time::timeout(Duration::from_secs(2), get_from(&bench, "198.51.100.7", path));
        assert_eq!(answer.await.expect(path).status, 200, "{path}");
    }
}

/// Every choice of lines is compressed once, in a place that has a limit.
#[tokio::test]
async fn a_choice_of_lines_is_compressed_once_for_all() {
    let bench = Bench::populated();
    let mut bodies = Vec::new();
    for path in ["kinds=bus,tram", "kinds=tram,bus", "kinds=bus,tram", "kinds=metro"] {
        let answer = get_from(&bench, "", &format!("/v1/routes?{path}")).await;
        assert_eq!(answer.headers["content-encoding"], "gzip");
        bodies.push(answer.body);
    }
    assert_eq!(bodies[0], bodies[1]);
    assert_ne!(bodies[0], bodies[3]);
    let plain = bench.get("/v1/routes?kinds=bus").await;
    assert!(!plain.headers.contains_key("content-encoding"));
    assert_eq!(plain.json()["items"].as_array().unwrap().len(), 2);
}

/// Two hundred requests for departures in a row are more than any screen makes.
#[tokio::test]
async fn departures_have_a_limit_of_their_own() {
    let bench = Bench::populated_with(&[("RATE_FACTOR", "1")]);
    let mut refused = 0;
    for _ in 0..80 {
        refused += u32::from(bench.get("/v1/stops/tec:B/departures").await.status == 429);
    }
    assert!((10..=20).contains(&refused), "{refused}");
    assert_eq!(bench.get("/v1/vehicles").await.status, 200, "the rest goes on");
}

fn positions(time: i64, padding: usize) -> String {
    let day = format_day(local_day(real_now())).replace('-', "");
    let feed = json!({"header": {"timestamp": time}, "entity": [{"id": "1", "vehicle": {
        "trip": {"tripId": "gt:tec:1-A", "routeId": "gr:tec:R1", "startDate": day},
        "position": {"latitude": 50.0, "longitude": 4.014}, "timestamp": time}}]});
    feed.to_string() + &" ".repeat(padding)
}

/// Serves `body` for the positions of the first carrier and tells how many times it
/// was asked for.
async fn polled(body: String) -> (Arc<bus_backend::app::App>, Arc<AtomicUsize>, tempfile::TempDir) {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let answer = move || async move {
        count.fetch_add(1, Ordering::SeqCst);
        body
    };
    let routes = axum::Router::new().route("/gtfs/feed/tec/rt/vehicle-position", get(answer));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, routes).await });
    let settings =
        [("FEED_MODE", "live"), ("BMC_PARTNER_KEY", "local-test"), ("UPSTREAM_URL", &url)];
    let Bench { app, engine, dir, .. } = Bench::with(&settings, Clock::Real);
    let second = Duration::from_millis(20);
    tokio::spawn(bus_backend::carriers::polling::run_at(app.clone(), engine, second));
    (app, asked, dir)
}

/// Milliseconds instead of seconds, or a wrong clock: shown as fresh for ever, and
/// the true feeds after it refused as older.
#[tokio::test]
async fn a_feed_from_the_future_is_refused() {
    for (time, padding, shown) in [
        (real_now(), 0, 1),
        (real_now() + 86_400, 0, 0),
        (real_now() * 1_000, 0, 0),
        // Good, but much larger than this feed can be.
        (real_now(), 5 << 20, 0),
    ] {
        let (app, asked, _dir) = polled(positions(time, padding)).await;
        for _ in 0..500 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if asked.load(Ordering::SeqCst) >= 2 {
                break;
            }
        }
        assert_eq!(app.state().vehicles.len(), shown, "{time} {padding}");
    }
}

fn archive(path: &Path, extra_routes: usize) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let today = local_day(real_now());
    for (name, mut text) in fixture() {
        match name {
            "calendar.txt" => {
                let (first, last) = (format_day(today - 5), format_day(today + 60));
                text = format!(
                    "service_id,start_date,end_date,monday,tuesday,wednesday,thursday,friday,\
                     saturday,sunday\nweek,{0},{1},1,1,1,1,1,1,1\nextra,{0},{1},1,1,1,1,1,1,1\n",
                    first.replace('-', ""),
                    last.replace('-', "")
                );
            }
            "calendar_dates.txt" => "service_id,date,exception_type\n".clone_into(&mut text),
            "feed_info.txt" => continue,
            "routes.txt" => {
                for number in 0..extra_routes {
                    text += &format!("3,gr:tec:X{number},{number},Extra,FFCD00,000000\n");
                }
            }
            _ => {}
        }
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

struct Server(Child, u16);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Server {
    fn start(dir: &Path, upstream: &str, carriers: &str) -> Self {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let server = Command::new(env!("CARGO_BIN_EXE_bus-backend"))
            .env("DATA_DIR", dir.join("data"))
            .env("CARRIERS_DIR", dir.join("carriers"))
            .env("CARRIERS", carriers)
            .env("FEED_MODE", "live")
            .env("BMC_PARTNER_KEY", "local-test")
            .env("UPSTREAM_URL", upstream)
            .env("LISTEN", format!("127.0.0.1:{port}"))
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self(server, port)
    }

    async fn lines(&self) -> Option<usize> {
        let url = format!("http://127.0.0.1:{}/v1/routes", self.1);
        for _ in 0..200 {
            if let Ok(answer) = reqwest::get(&url).await
                && let Ok(list) = answer.json::<Value>().await
            {
                return list["items"].as_array().map(Vec::len);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        None
    }
}

/// The archive is valid alone, and too large for the network. It took the place of
/// the good one, and the service could not start again.
#[tokio::test(flavor = "multi_thread")]
async fn an_archive_that_the_network_refuses_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("carriers/tec")).unwrap();
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    archive(&dir.path().join("carriers/tec/gtfs.zip"), 0);
    let large = dir.path().join("large.zip");
    archive(&large, 66_000);
    let bytes = std::fs::read(&large).unwrap();
    let routes = axum::Router::new()
        .route("/gtfs/feed/tec/static", get(move || async move { ([("etag", "\"x\"")], bytes) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, routes).await });

    let server = Server::start(dir.path(), &url, "tec");
    assert_eq!(server.lines().await, Some(2));
    let refused = dir.path().join("data/update/tec/static.rejected");
    for _ in 0..400 {
        if refused.is_file() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(refused.is_file(), "the archive is refused");
    assert_eq!(server.lines().await, Some(2));
    drop(server);
    assert_eq!(Server::start(dir.path(), &url, "tec").lines().await, Some(2), "after a restart");
}

/// An operator whose archive comes one byte at a time, for ever.
async fn dripping() -> (String, Arc<AtomicUsize>) {
    let others = Arc::new(AtomicUsize::new(0));
    let count = others.clone();
    let drip = || async {
        let pieces = futures_util::stream::unfold((), |()| async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            Some((Ok::<_, std::io::Error>("x"), ()))
        });
        Body::from_stream(pieces)
    };
    let other = move || async move {
        count.fetch_add(1, Ordering::SeqCst);
        axum::http::StatusCode::NOT_FOUND
    };
    let routes = axum::Router::new().route("/gtfs/feed/stibmivb/static", get(drip)).fallback(other);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, routes).await });
    (url, others)
}

/// Five hours of start, with the health check on red, for one slow operator.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_archive_does_not_delay_the_start() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("carriers/tec")).unwrap();
    archive(&dir.path().join("carriers/tec/gtfs.zip"), 0);
    let (url, _) = dripping().await;
    let server = Server::start(dir.path(), &url, "tec,stib");
    assert_eq!(server.lines().await, Some(2));
}
