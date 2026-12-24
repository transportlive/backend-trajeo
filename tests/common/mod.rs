//! A complete application on the small fixture network, without a server.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use bus_backend::api::router;
use bus_backend::app::App;
use bus_backend::clock::Clock;
use bus_backend::config::Config;
use bus_backend::feed::parse::{Observation, RawTripUpdate, RawVehicle, alerts};
use bus_backend::geo::Point5;
use bus_backend::live::engine::Engine;
use bus_backend::push::{Outcome, PushMessage, PushSender, SendFuture};
use bus_backend::store::sqlite::SqliteStore;
use bus_backend::testing::{DAY, line_timetable};
use bus_backend::time::service_origin;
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
    }
}

impl Bench {
    pub fn new() -> Self {
        Self::with(&[], Clock::Fixed(now()))
    }

    pub fn with(settings: &[(&str, &str)], clock: Clock) -> Self {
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
        let store = SqliteStore::open(&dir.path().join("bus.db")).unwrap();
        let (app, engine) = App::new(
            config,
            clock,
            Arc::new(line_timetable()),
            Arc::new(store),
            Box::new(outbox.clone()),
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
        self.engine.set_updates(vec![
            RawTripUpdate {
                trip_id: "1-A".into(),
                day: DAY,
                cancelled: false,
                observations: vec![observed],
                skipped: vec![],
            },
            RawTripUpdate {
                trip_id: "2-A".into(),
                day: DAY,
                cancelled: true,
                observations: vec![],
                skipped: vec![],
            },
        ]);
        let feed = format!(
            r#"{{"header":{{"timestamp":{0}}},"entity":[{{"id":"a1","alert":{{
            "activePeriod":[{{"start":{0}}}],
            "informedEntity":[{{"routeId":"gr:tec:R1","stopId":"gs:tec:B"}}],
            "headerText":{{"translation":[{{"language":"fr","text":"Travaux"}},{{"language":"en","text":"Works"}}]}},
            "url":{{"translation":[{{"language":"fr","text":"javascript:alert(1)"}}]}}}}}}]}}"#,
            now() - 60
        );
        self.engine.set_alerts(now(), alerts(feed.as_bytes()).unwrap().items);
        self.positions(4.014, now());
        self
    }

    /// Moves the first bus and publishes.
    pub fn positions(&mut self, lon: f64, time: i64) {
        self.engine.set_vehicles(
            time,
            vec![bus("1-A", "R1", 50.0, lon, time), bus("3-A", "R2", 50.01, 4.02, time)],
        );
        let state = self.engine.refresh(time);
        self.app.publish(state);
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
