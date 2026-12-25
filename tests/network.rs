//! Public endpoints, history, planner, socket and poller.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, header};
use common::{Bench, now};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[tokio::test]
async fn vehicles_and_their_next_stops() {
    let bench = Bench::populated();
    let answer = bench.get("/v1/vehicles").await;
    assert!(!String::from_utf8_lossy(&answer.body).contains("vehicleId"), "upstream id exposed");
    let list = answer.expect(200);
    assert_eq!(list["feedTime"], now());
    assert_eq!(list["items"].as_array().unwrap().len(), 2);
    let r2 = bench.get("/v1/vehicles?routes=tec:R2").await.expect(200);
    assert_eq!(r2["items"][0]["tripId"], "tec:3-A");
    let south = bench.get("/v1/vehicles?bbox=3.9,49.9,4.1,50.005").await.expect(200);
    assert_eq!(south["items"].as_array().unwrap().len(), 1);
    assert_eq!(bench.get("/v1/vehicles?bbox=5,50,4,51").await.code(), "bad_request");

    let handle = bench.handle("tec:1-A").await;
    let detail = bench.get(&format!("/v1/vehicles/{handle}")).await.expect(200);
    assert_eq!(
        (&detail["routeId"], &detail["startDate"]),
        (&json!("tec:R1"), &json!("2026-12-23"))
    );
    let stops = detail["nextStops"].as_array().unwrap();
    assert_eq!(stops[0]["stopId"], "tec:C");
    assert!(stops[0]["expected"].as_i64().unwrap() >= now());
    assert_eq!(stops.last().unwrap()["name"], "Namur Parc");
    assert_eq!(bench.get("/v1/vehicles/12").await.code(), "not_found");
    assert_eq!(bench.get("/v1/vehicles/abc").await.code(), "not_found");
}

#[tokio::test]
async fn routes_use_their_version_as_etag() {
    let bench = Bench::populated();
    let first = bench.get("/v1/routes").await;
    let etag = first.headers[header::ETAG].to_str().unwrap().to_owned();
    let body = first.expect(200);
    assert_eq!(etag, format!("\"{}-3\"", body["version"].as_str().unwrap()));
    assert_eq!(body["items"][1]["kind"], "bus");
    assert_eq!(body["items"][1]["index"], 1);
    for tag in [etag.clone(), format!("W/{etag}"), format!("\"x\", {etag}")] {
        let request = Request::get("/v1/routes").header(header::IF_NONE_MATCH, tag);
        let again = bench.send(request.body(Body::empty()).unwrap()).await;
        assert_eq!(again.status, 304);
        assert!(again.body.is_empty());
    }
    // Compressed once for all; the tag still works.
    let request = Request::get("/v1/routes").header(header::ACCEPT_ENCODING, "gzip, deflate");
    let packed = bench.send(request.body(Body::empty()).unwrap()).await;
    assert_eq!(packed.headers[header::CONTENT_ENCODING], "gzip");
    assert_eq!(packed.headers[header::ETAG], format!("W/{etag}"));
    let mut text = String::new();
    std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&packed.body[..]), &mut text)
        .unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&text).unwrap(), body);
    let request = Request::get("/v1/routes").header(header::IF_NONE_MATCH, "\"old\"");
    assert_eq!(bench.send(request.body(Body::empty()).unwrap()).await.status, 200);
}

#[tokio::test]
async fn route_and_stop_details() {
    let bench = Bench::populated();
    // The archive of the tests has no other language: an empty list, with its own tag.
    let names = bench.get("/v1/names?lang=nl").await;
    let tag = names.headers[header::ETAG].clone();
    assert_eq!(names.expect(200), json!({"language": "nl", "names": {}}));
    let request = Request::get("/v1/names?lang=nl").header(header::IF_NONE_MATCH, tag);
    bench.send(request.body(Body::empty()).unwrap()).await.expect(304);
    assert_eq!(bench.get("/v1/names?lang=xx").await.expect(200)["language"], "fr");

    let route = bench.get("/v1/routes/tec:R1").await.expect(200);
    assert_eq!(route["liveVehicles"], 1);
    let stops = route["directions"][0]["stops"].as_array().unwrap();
    assert_eq!((stops.len(), &stops[2]["sequence"]), (4, &json!(3)));
    assert_eq!(route["alerts"][0]["header"], "Travaux");
    assert_eq!(route["alerts"][0]["url"], json!(null), "only https links go through");
    let english = bench.get("/v1/routes/tec:R1?lang=en").await.expect(200);
    assert_eq!(english["alerts"][0]["header"], "Works");

    let ways = bench.get("/v1/shapes?routes=tec:R1,nope").await.expect(200);
    let ways = ways["items"].as_array().unwrap();
    assert_eq!((ways.len(), &ways[0]["routeId"]), (1, &json!("tec:R1")));
    let shown = &route["directions"][0]["shape"];
    assert!(shown.is_null() || ways[0]["shapes"].as_array().unwrap().contains(shown), "{ways:?}");
    assert_eq!(bench.get("/v1/shapes").await.code(), "bad_request");
    let many = vec!["tec:R1"; 21].join(",");
    assert_eq!(bench.get(&format!("/v1/shapes?routes={many}")).await.code(), "bad_request");

    let station = bench.get("/v1/stops/tec:s-c").await.expect(200);
    assert_eq!(station["stop"]["kind"], "station");
    assert_eq!(station["platforms"].as_array().unwrap().len(), 2);
    assert_eq!(station["routes"].as_array().unwrap().len(), 2);
    assert_eq!(bench.get("/v1/stops/nope").await.code(), "not_found");

    let area = bench.get("/v1/stops?bbox=3.99,49.99,4.03,50.002&kinds=stop").await.expect(200);
    assert_eq!((area["items"].as_array().unwrap().len(), &area["truncated"]), (5, &json!(false)));
    assert_eq!(bench.get("/v1/stops").await.code(), "bad_request");
    assert_eq!(bench.get("/v1/stops?bbox=3,49,5,51&kinds=x").await.code(), "bad_request");

    // The app stops at 100 letters, whatever their size in bytes.
    bench.get(&format!("/v1/search?q={}", "%C3%A9".repeat(100))).await.expect(200);
    assert_eq!(
        bench.get(&format!("/v1/search?q={}", "%C3%A9".repeat(101))).await.code(),
        "bad_request"
    );
    let found = bench.get("/v1/search?q=eglise").await.expect(200);
    assert_eq!(found["stops"][0]["id"], "tec:s-c");
    assert_eq!(found["routes"][0]["id"], "tec:R1");
}

#[tokio::test]
async fn departures_show_delays_and_cancellations() {
    let bench = Bench::populated();
    let list = bench.get("/v1/stops/tec:C/departures").await.expect(200);
    let items = list["items"].as_array().unwrap();
    assert_eq!(items[0]["tripId"], "tec:1-A");
    assert!(items[0]["live"].as_bool().unwrap() && items[0]["expected"].is_i64());
    let cancelled = items.iter().find(|d| d["tripId"] == "tec:2-A").unwrap();
    assert_eq!((&cancelled["cancelled"], &cancelled["expected"]), (&json!(true), &json!(null)));
    // Both platforms of the station, in time order; 3-A has already left C2.
    let station = bench.get("/v1/stops/tec:s-c/departures?limit=3").await.expect(200);
    let stops: Vec<_> = station["items"].as_array().unwrap().iter().map(|d| &d["stopId"]).collect();
    assert_eq!(stops, ["tec:C", "tec:C", "tec:C2"]);
    // The bus has left B; the terminus has no departures.
    let gone = bench.get("/v1/stops/tec:B/departures").await.expect(200);
    let today = |d: &&serde_json::Value| d["scheduled"].as_i64().unwrap() < now() + 3_600;
    let mut trips = gone["items"].as_array().unwrap().iter().filter(today);
    assert!(trips.all(|d| d["tripId"] != "tec:1-A"));
    let terminus = bench.get("/v1/stops/tec:D/departures").await.expect(200);
    assert_eq!(terminus["items"], json!([]));
}

#[tokio::test]
async fn alerts_can_be_filtered() {
    let bench = Bench::populated();
    let filters = [("", 1), ("routeId=tec:R2", 0), ("stopId=tec:s-b", 1), ("state=upcoming", 0)];
    for (query, expected) in filters {
        let list = bench.get(&format!("/v1/alerts?{query}")).await.expect(200);
        assert_eq!(list["items"].as_array().unwrap().len(), expected, "{query}");
    }
    let found = bench.get("/v1/alerts").await.expect(200)["items"][0].clone();
    let id = found["id"].as_str().unwrap().replace(':', "%3A");
    let alone = bench.get(&format!("/v1/alerts/{id}")).await.expect(200);
    assert_eq!(alone, found, "one alert, as in the list");
    assert_eq!(bench.get(&format!("/v1/alerts/{id}?lang=nl")).await.expect(200)["id"], found["id"]);
    assert_eq!(bench.get("/v1/alerts/nope").await.code(), "not_found");
    assert_eq!(bench.get("/v1/alerts?state=x").await.code(), "bad_request");
    assert_eq!(bench.get("/v1/alerts?cursor=x").await.code(), "bad_request");
}

/// Two alerts at most would be read one by one: here only their number, for many lines.
#[tokio::test]
async fn the_state_of_followed_lines_counts_alerts_and_cancelled_trips() {
    let bench = Bench::populated();
    let list = bench.get("/v1/disruptions?routes=tec:R1,tec:R2,tec:none").await.expect(200);
    assert_eq!(
        list["items"],
        json!([
            {"routeId": "tec:R1", "alerts": 1, "cancelled": 1},
            {"routeId": "tec:R2", "alerts": 0, "cancelled": 0},
        ])
    );
    assert_eq!(bench.get("/v1/disruptions").await.code(), "bad_request");
    let many = vec!["tec:R1"; 51].join(",");
    assert_eq!(bench.get(&format!("/v1/disruptions?routes={many}")).await.code(), "bad_request");
}

#[tokio::test]
async fn plan_with_a_change() {
    let bench = Bench::new();
    let body = json!({"from": {"lat": 50.0, "lon": 4.0}, "to": {"lat": 50.05, "lon": 4.02},
        "time": now() - 600});
    let answer = bench.post("/v1/plan", body.clone()).await.expect(200);
    assert_eq!(answer["walkingApproximate"], true);
    assert_eq!(answer["ranking"], "earliestArrival");
    let legs = answer["itineraries"][0]["legs"].as_array().unwrap();
    let buses: Vec<_> = legs.iter().filter(|l| l["mode"] == "bus").map(|l| &l["routeId"]).collect();
    assert_eq!(buses, ["tec:R1", "tec:R2"]);

    // With live data, 3-A has left without the passenger and 2-A is cancelled:
    // the next chance is the same bus tomorrow, not a night at the change.
    let late = Bench::populated().post("/v1/plan", body).await.expect(200);
    let options = late["itineraries"].as_array().unwrap();
    assert_eq!(options.len(), 1);
    assert!(options[0]["departure"].as_i64().unwrap() > now() + 86_000);

    let place = json!({"lat": 50.0, "lon": 4.0});
    let bad = json!({"from": {"lat": 95.0, "lon": 4.0}, "to": place});
    assert_eq!(bench.post("/v1/plan", bad).await.code(), "bad_request");
    let far_future = json!({"from": place, "to": place, "time": i64::MAX});
    assert_eq!(bench.post("/v1/plan", far_future).await.code(), "bad_request");
}

#[tokio::test]
async fn history_returns_length_prefixed_snapshots() {
    let mut bench = Bench::populated_until(&[], now() + 30);
    bench.positions(4.016, now() + 30);
    let range = bench.get("/v1/history/range").await.expect(200);
    assert_eq!((&range["from"], &range["to"]), (&json!(now()), &json!(now() + 30)));
    let answer = bench.get(&format!("/v1/history?from={}&to={}", now(), now() + 60)).await;
    assert_eq!(answer.status, 200);
    let live = bench.handle("tec:1-A").await as u32;
    let (mut rest, mut frames) = (&answer.body[..], 0);
    while !rest.is_empty() {
        let length = u32_at(rest, 0) as usize;
        let frame = &rest[4..4 + length];
        assert_eq!((frame[0], frame[1], u16_at(frame, 2)), (1, 0, 2));
        for i in 0..2 {
            let record = &frame[12 + i * 24..][..24];
            assert_eq!(record[21], 255, "no speed");
            assert_ne!(u32_at(record, 0), live, "live handles must not leak");
        }
        frames += 1;
        rest = &rest[4 + length..];
    }
    assert_eq!(frames, 2);
    for (from, to) in [(now(), now() + 1_801), (i64::MIN, i64::MAX), (now(), now() - 1)] {
        let path = format!("/v1/history?from={from}&to={to}");
        assert_eq!(bench.get(&path).await.code(), "bad_request");
    }
}

#[tokio::test]
async fn config_tickets_open_data_and_probes() {
    let bench = Bench::populated();
    let answer = bench.get("/v1/config").await;
    assert_eq!(answer.headers["x-service-time"], now().to_string());
    assert_eq!(answer.headers["x-content-type-options"], "nosniff");
    let config = answer.expect(200);
    assert_eq!((&config["photosEnabled"], &config["minimumAge"]), (&json!(false), &json!(13)));
    assert_eq!(config["attribution"]["text"], "Source: LETEC – Open Data – 2026-12-22");

    let tickets = bench.get("/v1/carriers/tec/tickets").await.expect(200);
    assert_eq!(tickets["officialOnly"], true);
    assert!(tickets["purchase"]["website"].as_str().unwrap().starts_with("https://www.letec.be"));

    let stats = bench.get("/v1/open/stats").await.expect(200);
    assert_eq!((&stats["vehicles"], &stats["cancelledTrips"]), (&json!(2), &json!(1)));
    assert_eq!(bench.get("/v1/open/datasets").await.expect(200)["items"], json!([]));
    for file in ["punctuality-2026-12.csv", "..%2Fbus.db", "punctuality-..%2F..%2Fx.csv"] {
        assert_eq!(bench.get(&format!("/v1/open/datasets/{file}")).await.code(), "not_found");
    }
    assert_eq!(bench.get("/healthz").await.body, b"ok");
    assert_eq!(bench.get("/readyz").await.expect(200)["vehicles"], 2);
    assert_eq!(Bench::new().get("/readyz").await.status, 503, "no feed yet");
    assert_eq!(bench.get("/v1/unknown").await.code(), "not_found");
}

/// Every documented operation is served, and private ones refuse anonymous calls.
#[tokio::test]
async fn documented_operations_exist() {
    let bench = Bench::populated();
    let document = bench.get("/v1/openapi.json").await.expect(200);
    let mut count = 0;
    for (path, operations) in document["paths"].as_object().unwrap() {
        for (method, operation) in operations.as_object().unwrap() {
            let method: Method = method.to_uppercase().parse().unwrap();
            let concrete = path
                .replace("{kind}", "route")
                .replace("{file}", "320.webp")
                .replace("{id}", "tec:R1")
                .replace("{handle}", "1");
            let answer = bench.call(method.clone(), &concrete, None, None).await;
            let text = String::from_utf8_lossy(&answer.body);
            assert!(answer.status != 405 && !text.contains("no such endpoint"), "{method} {path}");
            let is_optional = |s: &Value| s.as_array().unwrap().contains(&json!({}));
            if operation.get("security").is_some_and(|s| !is_optional(s)) {
                assert_eq!(answer.status, 401, "{method} {path}");
            }
            count += 1;
        }
    }
    assert!(count > 45);
}

#[tokio::test]
async fn cors_allows_only_configured_origins() {
    let bench = Bench::populated_with(&[("CORS_ORIGINS", "https://app.example.org")]);
    for (origin, allowed) in [("https://app.example.org", true), ("https://evil.example", false)] {
        let request = Request::get("/v1/config").header(header::ORIGIN, origin);
        let answer = bench.send(request.body(Body::empty()).unwrap()).await;
        assert_eq!(answer.headers.contains_key("access-control-allow-origin"), allowed);
    }
}

#[tokio::test]
async fn limits_answer_with_a_delay() {
    let bench = Bench::populated_with(&[("RATE_FACTOR", "0.1")]);
    for _ in 0..3 {
        bench.get("/v1/search?q=a").await.expect(200);
    }
    let last = bench.get("/v1/search?q=a").await;
    assert_eq!((last.status.as_u16(), last.code().as_str()), (429, "rate_limited"));
    assert!(last.headers.contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn oversized_and_malformed_bodies() {
    let bench = Bench::populated();
    let big = json!({"email": "a@b.cd", "password": "x".repeat(20_000)});
    assert_eq!(bench.post("/v1/auth/login", big).await.code(), "payload_too_large");
    let answer = bench.post("/v1/auth/login", json!({"email": 5, "password": "echo-me"})).await;
    assert!(!String::from_utf8_lossy(&answer.body).contains("echo-me"));
    assert_eq!(answer.code(), "bad_request");
    let request = Request::post("/v1/plan").body(Body::from("{}")).unwrap();
    assert_eq!(bench.send(request).await.code(), "unsupported_media");
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn listen(bench: &Bench) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service = bench.router.clone().into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await });
    address
}

async fn connect(address: SocketAddr) -> Socket {
    tokio_tungstenite::connect_async(format!("ws://{address}/v1/live")).await.unwrap().0
}

/// Next binary frame; pings are skipped.
async fn frame(socket: &mut Socket) -> Vec<u8> {
    loop {
        let next = timeout(Duration::from_secs(5), socket.next()).await.unwrap();
        if let Message::Binary(bytes) = next.unwrap().unwrap() {
            return bytes.to_vec();
        }
    }
}

#[tokio::test]
async fn socket_sends_a_snapshot_then_deltas() {
    let mut bench = Bench::populated();
    let mut socket = connect(listen(&bench).await).await;
    let area = r#"{"type":"subscribe","bbox":[3.99,49.99,4.017,50.005]}"#;
    socket.send(Message::text(area)).await.unwrap();
    let first = frame(&mut socket).await;
    assert_eq!((first[0], first[1], u16_at(&first, 2), u16_at(&first, 4)), (1, 0, 1, 0));
    assert_eq!(i64::from(u32_at(&first, 8)), now());
    let handle = u32_at(&first, 12);
    assert_eq!(u32_at(&first, 20), 401_400, "longitude x 1e5");

    bench.positions(4.016, now() + 15);
    let delta = frame(&mut socket).await;
    assert_eq!((delta[1], u16_at(&delta, 2), u32_at(&delta, 12)), (1, 1, handle));

    // The bus leaves the area.
    bench.positions(4.019, now() + 30);
    let delta = frame(&mut socket).await;
    assert_eq!((u16_at(&delta, 2), u16_at(&delta, 4), u32_at(&delta, 12)), (0, 1, handle));

    // A new subscription replaces the previous one.
    socket.send(Message::text(r#"{"type":"subscribe","routes":["tec:R2"]}"#)).await.unwrap();
    let other = frame(&mut socket).await;
    assert_eq!((other[1], u16_at(&other, 2)), (0, 1));
    assert_ne!(u32_at(&other, 12), handle);
}

#[tokio::test]
async fn socket_refuses_nonsense_and_too_many_connections() {
    let bench = Bench::populated_with(&[("MAX_SOCKETS_PER_IP", "2")]);
    let address = listen(&bench).await;
    let mut first = connect(address).await;
    let _second = connect(address).await;
    let third = tokio_tungstenite::connect_async(format!("ws://{address}/v1/live")).await;
    assert!(third.is_err());
    first.send(Message::text("nonsense")).await.unwrap();
    let closed = timeout(Duration::from_secs(5), async {
        while let Some(Ok(message)) = first.next().await {
            if let Message::Close(Some(frame)) = message {
                return u16::from(frame.code);
            }
        }
        0
    });
    assert_eq!(closed.await.unwrap(), 1008);
    // The seat is free again.
    tokio::time::sleep(Duration::from_millis(100)).await;
    connect(address).await;
}
