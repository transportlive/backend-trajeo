//! A complete application on the small fixture network, without a server.
#![allow(dead_code)]

pub mod mail_server;
pub mod people;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use bus_backend::app::App;
use bus_backend::carriers::Registry;
use bus_backend::carriers::gtfs_rt::alerts;
use bus_backend::carriers::model::{Observation, RawTripUpdate, RawVehicle};
use bus_backend::carriers::tec::model::IMPORT;
use bus_backend::core::clock::Clock;
use bus_backend::core::config::Config;
use bus_backend::core::database::Database;
use bus_backend::core::geo::Point5;
use bus_backend::core::time::service_origin;
use bus_backend::modules::notifications::push::{Outcome, PushMessage, PushSender, SendFuture};
use bus_backend::modules::vehicles::engine::Engine;
use bus_backend::router::router;
use bus_backend::testing::{DAY, line_timetable};
use bus_backend::timetable::Timetable;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

/// 08:03 on the Wednesday of the fixture.
pub fn now() -> i64 {
    service_origin(DAY) + 8 * 3_600 + 180
}

/// Messages received, and whether the service is down.
#[derive(Clone, Default)]
pub struct Outbox(pub Arc<Mutex<Vec<PushMessage>>>, pub Arc<AtomicBool>);

impl PushSender for Outbox {
    fn send<'a>(&'a self, messages: &'a [PushMessage]) -> SendFuture<'a> {
        if self.1.load(Ordering::Relaxed) {
            return Box::pin(async { Ok(vec![Outcome::Unsent; messages.len()]) });
        }
        self.0.lock().unwrap().extend_from_slice(messages);
        Box::pin(async { Ok(vec![Outcome::Accepted; messages.len()]) })
    }
}

pub struct Bench {
    pub app: Arc<App>,
    pub engine: Engine,
    pub router: Router,
    pub outbox: Outbox,
    pub dir: tempfile::TempDir,
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    pub fn code(&self) -> String {
        self.json()["error"]["code"].as_str().unwrap_or_default().to_owned()
    }

    #[track_caller]
    pub fn expect(self, status: u16) -> Value {
        assert_eq!(self.status.as_u16(), status, "{}", String::from_utf8_lossy(&self.body));
        self.json()
    }
}

pub fn bus(trip: &str, route: &str, lat: f64, lon: f64, time: i64) -> RawVehicle {
    RawVehicle {
        trip_id: trip.into(),
        route_id: route.into(),
        day: DAY,
        point: Point5::from_degrees(lat, lon),
        bearing: Some(90),
        speed_kmh: Some(30),
        sequence: None,
        stopped: false,
        time,
        ..RawVehicle::default()
    }
}

impl Bench {
    pub fn new() -> Self {
        Self::with(&[], Clock::Fixed(now()))
    }

    pub fn with(settings: &[(&str, &str)], clock: Clock) -> Self {
        Self::of(settings, clock, line_timetable(), bus_backend::testing::carriers())
    }

    /// With other carriers and their timetable.
    pub fn of(
        settings: &[(&str, &str)],
        clock: Clock,
        timetable: Timetable,
        carriers: Registry,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().to_string_lossy().into_owned();
        let config = Config::from_lookup(&|name| {
            let set = settings.iter().find(|(n, _)| *n == name).map(|(_, v)| (*v).to_owned());
            set.or_else(|| match name {
                "DATA_DIR" => Some(data.clone()),
                // The limits have their own test.
                "RATE_FACTOR" => Some("1000".into()),
                // Off by default; most tests of the history need it.
                "HISTORY_FILM" => Some("all".into()),
                _ => None,
            })
        })
        .unwrap();
        let outbox = Outbox::default();
        let store = Database::open(&dir.path().join("bus.db")).unwrap();
        let (app, engine) = App::with_carriers(
            config,
            clock,
            Arc::new(timetable),
            Arc::new(store),
            Box::new(outbox.clone()),
            carriers,
        )
        .unwrap();
        Self { router: router(app.clone()), app, engine, outbox, dir }
    }

    /// One late bus on R1 between B and C, one on R2, a cancelled trip, an alert.
    pub fn populated() -> Self {
        Self::populated_with(&[])
    }

    pub fn populated_with(settings: &[(&str, &str)]) -> Self {
        Self::populated_until(settings, now())
    }

    /// The same, when it is `clock` for the server: history ends there.
    pub fn populated_until(settings: &[(&str, &str)], clock: i64) -> Self {
        Self::with(settings, Clock::Fixed(clock)).populate()
    }

    pub fn populate(mut self) -> Self {
        let observed = Observation { sequence: 2, delay: 60, time: now() - 60 };
        self.engine.set_updates(
            "tec",
            now(),
            vec![
                RawTripUpdate {
                    trip_id: "tec:1-A".into(),
                    day: DAY,
                    cancelled: false,
                    observations: vec![observed],
                    skipped: vec![],
                    ..RawTripUpdate::default()
                },
                RawTripUpdate {
                    trip_id: "tec:2-A".into(),
                    day: DAY,
                    cancelled: true,
                    observations: vec![],
                    skipped: vec![],
                    ..RawTripUpdate::default()
                },
            ],
        );
        let feed = format!(
            r#"{{"header":{{"timestamp":{0}}},"entity":[{{"id":"a1","alert":{{
            "activePeriod":[{{"start":{0}}}],
            "informedEntity":[{{"routeId":"gr:tec:R1","stopId":"gs:tec:B"}}],
            "headerText":{{"translation":[{{"language":"fr","text":"Travaux"}},{{"language":"en","text":"Works"}}]}},
            "url":{{"translation":[{{"language":"fr","text":"javascript:alert(1)"}}]}}}}}}]}}"#,
            now() - 60
        );
        self.engine.set_alerts(
            "tec",
            now(),
            alerts(feed.as_bytes(), &IMPORT.naming).unwrap().items,
        );
        self.positions(4.014, now());
        self
    }

    /// Moves the first bus and publishes.
    pub fn positions(&mut self, lon: f64, time: i64) {
        self.engine.set_vehicles(
            "tec",
            time,
            vec![
                bus("tec:1-A", "tec:R1", 50.0, lon, time),
                bus("tec:3-A", "tec:R2", 50.01, 4.02, time),
            ],
        );
        let state = self.engine.refresh(time);
        self.app.publish(state);
    }

    /// Straight in the file, past the program.
    pub fn sql(&self, sql: &str, values: impl rusqlite::Params) -> usize {
        let db = rusqlite::Connection::open(self.dir.path().join("bus.db")).unwrap();
        db.execute(sql, values).unwrap()
    }

    pub async fn send(&self, request: Request<Body>) -> Answer {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let body = body.collect().await.unwrap().to_bytes().to_vec();
        Answer { status: parts.status, headers: parts.headers, body }
    }

    pub async fn call(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Answer {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = match body {
            Some(body) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.send(request.body(body).unwrap()).await
    }

    pub async fn get(&self, path: &str) -> Answer {
        self.call(Method::GET, path, None, None).await
    }

    pub async fn get_as(&self, token: &str, path: &str) -> Answer {
        self.call(Method::GET, path, Some(token), None).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Answer {
        self.call(Method::POST, path, None, Some(body)).await
    }

    pub async fn post_as(&self, token: &str, path: &str, body: Value) -> Answer {
        self.call(Method::POST, path, Some(token), Some(body)).await
    }

    /// Creates an account; returns the whole session.
    pub async fn register(&self, name: &str) -> Value {
        self.post("/v1/auth/register", registration(name)).await.expect(201)
    }

    pub async fn token(&self, name: &str) -> String {
        self.register(name).await["accessToken"].as_str().unwrap().to_owned()
    }

    pub async fn handle(&self, trip: &str) -> u64 {
        let list = self.get("/v1/vehicles").await.expect(200);
        let items = list["items"].as_array().unwrap();
        items.iter().find(|v| v["tripId"] == trip).unwrap()["handle"].as_u64().unwrap()
    }
}

/// Passphrases are derived from the name; they only exist in a temporary folder.
pub fn passphrase(name: &str) -> String {
    format!("{name} {name} {name}")
}

pub fn registration(name: &str) -> Value {
    json!({
        "email": format!("{name}@example.org"),
        "password": passphrase(name),
        "displayName": name,
        "birthDate": "1990-05-17",
        "termsVersion": "2026-12",
    })
}

pub fn picture() -> Vec<u8> {
    let image = image::RgbImage::from_fn(800, 600, |x, y| image::Rgb([x as u8, y as u8, 90]));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

pub async fn upload(bench: &Bench, token: &str, image: &[u8], license: &str) -> Answer {
    let mut body = Vec::new();
    let fields = [("routeId", "tec:R1"), ("vehicleModel", "Citaro"), ("licenseVersion", license)];
    for (name, value) in fields {
        let head = format!("--XX\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n");
        body.extend(head.bytes().chain(value.bytes()).chain(*b"\r\n"));
    }
    body.extend(
        b"--XX\r\nContent-Disposition: form-data; name=\"image\"; filename=\"../../x.png\"\r\n",
    );
    body.extend(b"Content-Type: image/png\r\n\r\n");
    body.extend(image);
    body.extend(b"\r\n--XX--\r\n");
    let request = Request::post("/v1/photos")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=XX")
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    bench.send(request.body(Body::from(body)).unwrap()).await
}

pub fn stored_files(bench: &Bench) -> usize {
    std::fs::read_dir(bench.dir.path().join("photos")).unwrap().count()
}
