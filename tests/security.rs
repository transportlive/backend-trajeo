//! One test or more per finding of `docs/security/audit.md`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, header};
use bus_backend::core::clock::Clock;
use bus_backend::core::limits::rate::{Limiter, Rule};
use bus_backend::core::server::{Limits, serve};
use common::{Answer, Bench, now, passphrase};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

/// A request that comes from `address`, through one trusted proxy.
async fn send_from(
    bench: &Bench,
    address: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Value,
) -> Answer {
    let mut request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-forwarded-for", address);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    bench.send(request.body(Body::from(body.to_string())).unwrap()).await
}

fn device(number: usize) -> String {
    format!("3f0c7b52-0000-4000-8000-{number:012}")
}

const PROXIED: [(&str, &str); 1] = [("TRUSTED_PROXIES", "1")];
const REPORTS: &str = "/v1/reports/crowding";

#[test]
fn an_image_too_large_once_decoded_is_refused() {
    // 16 megapixels are allowed, but this one takes 128 MB in memory.
    let image = image::ImageBuffer::from_pixel(4_000, 4_000, image::Rgba([7u16, 7, 7, u16::MAX]));
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba16(image).write_to(&mut png, image::ImageFormat::Png).unwrap();
    assert!(png.get_ref().len() < bus_backend::modules::photos::images::MAX_UPLOAD_BYTES);
    assert!(bus_backend::modules::photos::images::decode_upload(png.get_ref()).is_err());
}

async fn listen(bench: &Bench) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let limits = Limits::new(&bench.app.config);
    tokio::spawn(serve(listener, bench.router.clone(), limits, std::future::pending()));
    address
}

#[tokio::test]
async fn a_flood_of_subscriptions_is_not_answered_one_by_one() {
    let bench = Bench::populated();
    let url = format!("ws://{}/v1/live", listen(&bench).await);
    let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    // Fewer messages than the socket accepts in a minute, the answers to the pings
    // included: this is not about that limit.
    for i in 0..40 {
        let west = 3.0 + f64::from(i) / 100.0;
        let area = format!(r#"{{"type":"subscribe","bbox":[{west},49.9,4.5,50.1]}}"#);
        if socket.send(Message::text(area)).await.is_err() {
            break;
        }
    }
    let mut frames = 0;
    let count = async {
        while let Some(Ok(message)) = socket.next().await {
            frames += u32::from(matches!(message, Message::Binary(_)));
        }
    };
    let _ = tokio::time::timeout(Duration::from_millis(1_500), count).await;
    assert!((1..=20).contains(&frames), "{frames} snapshots");
}

#[tokio::test]
async fn one_address_cannot_announce_a_full_bus() {
    let bench = Bench::populated_with(&PROXIED);
    let handle = bench.handle("tec:1-A").await;
    let body = json!({"vehicleHandle": handle, "level": 3, "lat": 50.0, "lon": 4.0141});
    let mut last = Value::Null;
    for i in 0..6 {
        let id = device(i);
        let headers = [("x-device-id", id.as_str())];
        last = send_from(&bench, "81.240.1.2", REPORTS, &headers, body.clone()).await.expect(200);
    }
    assert_ne!(last["crowding"]["level"], 3, "{last}");
    assert_eq!(last["crowding"]["reports"], 1, "one source, whatever the device ids");
}

#[tokio::test]
async fn nobody_can_lock_the_account_of_someone_else() {
    let bench = Bench::with(&[PROXIED[0], ("RATE_FACTOR", "1")], Clock::Fixed(now()));
    bench.register("anna").await;
    let attempt = |address: &'static str, password: String| {
        let body = json!({"email": "anna@example.org", "password": password});
        send_from(&bench, address, "/v1/auth/login", &[], body)
    };
    for _ in 0..5 {
        assert_eq!(attempt("81.240.1.2", passphrase("guess")).await.code(), "invalid_credentials");
    }
    // The attacker is stopped, the owner is not.
    assert_eq!(attempt("81.240.1.2", passphrase("guess")).await.code(), "rate_limited");
    attempt("81.240.7.7", passphrase("anna")).await.expect(200);
}

#[tokio::test]
async fn an_email_does_not_designate_a_moderator() {
    let bench = Bench::new();
    bench.register("judge").await;
    let by_email = bench.app.store(|s| s.set_moderator("judge@example.org", true)).await.unwrap();
    assert!(!by_email);
}

#[tokio::test]
async fn a_stolen_access_token_is_worth_little() {
    let bench = Bench::new();
    let session = bench.register("anna").await;
    let token = session["accessToken"].as_str().unwrap();
    // Without the password, the account cannot be deleted.
    let refused = bench.call(Method::DELETE, "/v1/me", Some(token), Some(json!({}))).await;
    assert_ne!(refused.status, 204);
    // After signing out, it opens nothing.
    let refresh = json!({"refreshToken": session["refreshToken"]});
    bench.post("/v1/auth/logout", refresh).await.expect(204);
    assert_eq!(bench.get_as(token, "/v1/me").await.status, 401);
}

#[tokio::test]
async fn a_password_change_ends_every_access_token() {
    let bench = Bench::new();
    let stolen = bench.token("anna").await;
    let login = json!({"email": "anna@example.org", "password": passphrase("anna")});
    let session = bench.post("/v1/auth/login", login).await.expect(200);
    let own = session["accessToken"].as_str().unwrap();
    let change =
        json!({"currentPassword": passphrase("anna"), "newPassword": passphrase("changed")});
    bench.call(Method::PATCH, "/v1/me", Some(own), Some(change)).await.expect(200);
    assert_eq!(bench.get_as(&stolen, "/v1/me").await.status, 401);
    assert_eq!(bench.get_as(own, "/v1/me").await.status, 401);
}

#[tokio::test]
async fn a_proxy_that_writes_the_port_is_understood() {
    let bench = Bench::populated_with(&[PROXIED[0], ("RATE_FACTOR", "0.05")]);
    // Two clients behind the same proxy do not share a bucket.
    for (address, expected) in [("81.240.1.2:5000", 429), ("[2a02:a03f::7]:41000", 200)] {
        let mut last = 0;
        for _ in 0..if expected == 429 { 3 } else { 1 } {
            let request = Request::get("/v1/search?q=a").header("x-forwarded-for", address);
            last = bench.send(request.body(Body::empty()).unwrap()).await.status.as_u16();
        }
        assert_eq!(last, expected, "{address}");
    }
}

#[tokio::test]
async fn history_does_not_hold_the_positions_of_the_live_map() {
    let mut bench = Bench::populated_until(&[], now() + 60);
    bench.positions(4.01437, now() + 30);
    let path = format!("/v1/history?from={}&to={}", now() - 60, now() + 60);
    let body = bench.get(&path).await.body;
    assert!(body.len() > 100);
    let mut rest = &body[..];
    while !rest.is_empty() {
        let length = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
        let frame = &rest[4..4 + length];
        let frame_time = u32::from_le_bytes(frame[8..12].try_into().unwrap());
        for record in frame[12..].chunks(24) {
            let lat = i32::from_le_bytes(record[4..8].try_into().unwrap());
            let lon = i32::from_le_bytes(record[8..12].try_into().unwrap());
            let delay = i16::from_le_bytes(record[14..16].try_into().unwrap());
            let time = u32::from_le_bytes(record[16..20].try_into().unwrap());
            assert_eq!((lat % 100, lon % 100), (0, 0), "about 100 m");
            assert!(delay == i16::MIN || delay % 60 == 0, "whole minutes: {delay}");
            assert_eq!(time, frame_time, "no time of its own");
        }
        rest = &rest[4 + length..];
    }
}

#[test]
fn a_flood_of_addresses_does_not_reset_the_limits() {
    let limiter = Limiter::new(1.0);
    while limiter.check(Rule::Account, "victim").is_ok() {}
    for rule in [Rule::General, Rule::Account] {
        for i in 0..200_101 {
            let _ = limiter.check(rule, &format!("{i}"));
        }
    }
    assert!(limiter.check(Rule::Account, "victim").is_err());
}

const PHOTOS: [(&str, &str); 2] = [("PHOTOS_ENABLED", "true"), ("PHOTO_DELAY_HOURS", "0")];

fn picture() -> Vec<u8> {
    let image = image::RgbImage::from_fn(400, 400, |x, y| image::Rgb([x as u8, y as u8, 90]));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

async fn upload(bench: &Bench, token: &str) -> Answer {
    let mut body = Vec::new();
    for (name, value) in [("routeId", "tec:R1"), ("licenseVersion", "2026-12")] {
        let head = format!("--XX\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n");
        body.extend(head.bytes().chain(value.bytes()).chain(*b"\r\n"));
    }
    body.extend(b"--XX\r\nContent-Disposition: form-data; name=\"image\"; filename=\"x\"\r\n\r\n");
    body.extend(picture());
    body.extend(b"\r\n--XX--\r\n");
    let request = Request::post("/v1/photos")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=XX")
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    bench.send(request.body(Body::from(body)).unwrap()).await
}

async fn moderator(bench: &Bench) -> String {
    let session = bench.register("judge").await;
    let id = session["user"]["id"].as_str().unwrap().to_owned();
    bench.app.store(move |s| s.set_moderator(&id, true)).await.unwrap();
    session["accessToken"].as_str().unwrap().to_owned()
}

async fn published_photo(bench: &Bench, judge: &str) -> String {
    let anna = bench.token("anna").await;
    let photo = upload(bench, &anna).await.expect(201);
    let id = photo["id"].as_str().unwrap().to_owned();
    let path = format!("/v1/moderation/photos/{id}");
    bench.post_as(judge, &path, json!({"decision": "approve"})).await.expect(200);
    id
}

#[tokio::test]
async fn a_person_on_a_photo_is_seen_first() {
    let settings = [&PHOTOS[..], &PROXIED[..]].concat();
    let bench = Bench::populated_with(&settings);
    let judge = moderator(&bench).await;
    let photo = published_photo(&bench, &judge).await;
    let path = format!("/v1/photos/{photo}/flag");
    for i in 0..100 {
        let noise = json!({"reason": "other", "explanation": "noise", "goodFaith": true});
        let from = format!("81.240.{}.{}", i / 200, i % 200);
        send_from(&bench, &from, &path, &[], noise).await.expect(201);
    }
    let real = json!({"reason": "person", "explanation": "On me voit", "goodFaith": true});
    let notice = send_from(&bench, "81.241.0.1", &path, &[], real).await.expect(201);
    let queue = "/v1/moderation/notices";
    let open = bench.get_as(&judge, queue).await.expect(200);
    assert_eq!(open["items"][0]["noticeId"], notice["noticeId"]);
    assert_eq!(
        (&open["items"][0]["urgent"], &open["items"][0]["openForPhoto"]),
        (&json!(true), &json!(101))
    );
    // Three of them stand for the others, which leaves room for other photos.
    assert_eq!(open["items"].as_array().unwrap().len(), 3);
    let page = bench.get_as(&judge, &format!("{queue}?limit=2")).await.expect(200);
    let cursor = page["nextCursor"].as_str().unwrap();
    let last = bench.get_as(&judge, &format!("{queue}?limit=2&cursor={cursor}")).await.expect(200);
    assert_eq!((last["items"].as_array().unwrap().len(), &last["nextCursor"]), (1, &Value::Null));
    // One address cannot fill the queue about a photo.
    for expected in [201, 201, 429] {
        let noise = json!({"reason": "other", "explanation": "more", "goodFaith": true});
        let answer = send_from(&bench, "81.241.0.1", &path, &[], noise).await;
        assert_eq!(answer.status, expected);
    }
    // One decision empties it.
    let decision = json!({"decision": "remove", "reason": "Someone can be recognised"});
    let target = format!("{queue}/{}", notice["noticeId"].as_str().unwrap());
    bench.post_as(&judge, &target, decision).await.expect(200);
    assert_eq!(bench.get_as(&judge, queue).await.expect(200)["items"], json!([]));
    // Their copy of their data holds what a moderator decided.
    let copy = bench.get_as(&judge, "/v1/me/export").await.expect(200);
    let decided = copy["moderationDecisions"].as_array().unwrap();
    assert_eq!(decided[0]["subject"], format!("photo:{photo}"));
    assert_eq!((decided.len(), &decided[0]["decision"]), (105, &json!("approved")));
}

#[tokio::test]
async fn addresses_cannot_be_probed_in_series() {
    let bench = Bench::with(&[PROXIED[0], ("RATE_FACTOR", "1")], Clock::Fixed(now()));
    bench.register("anna").await;
    let probe = |address: &'static str| {
        let body = common::registration("anna");
        send_from(&bench, address, "/v1/auth/register", &[], body)
    };
    for _ in 0..5 {
        assert_eq!(probe("81.240.1.2").await.code(), "email_taken");
    }
    assert_eq!(probe("81.240.1.2").await.code(), "rate_limited");
    assert_eq!(probe("81.240.7.7").await.code(), "email_taken");
}

#[tokio::test]
async fn personal_data_of_notices_expires() {
    const DAY: i64 = 86_400;
    let settings = [&PHOTOS[..], &PROXIED[..]].concat();
    let bench = Bench::populated_with(&settings);
    let judge = moderator(&bench).await;
    let photo = published_photo(&bench, &judge).await;
    let body = json!({"reason": "person", "explanation": "My face", "goodFaith": true,
        "contactName": "Someone", "contactEmail": "someone@example.org"});
    let path = format!("/v1/photos/{photo}/flag");
    send_from(&bench, "81.240.1.2", &path, &[], body).await.expect(201);
    let contact = |days: i64| {
        let app = bench.app.clone();
        async move {
            let later = bus_backend::core::clock::real_now() + days * DAY;
            app.store(move |s| {
                s.purge_photos(later)?;
                Ok(s.open_notices(0, 1)?[0].notice.contact_email.clone())
            })
            .await
            .unwrap()
        }
    };
    assert!(contact(30).await.is_some(), "still needed to answer");
    assert!(contact(400).await.is_none());
}

#[tokio::test]
async fn a_period_before_the_recording_is_empty() {
    let mut bench = Bench::populated();
    // Closes a first block.
    bench.positions(4.016, now() + 1_000);
    let answer = bench.get("/v1/history?from=0&to=0").await;
    assert_eq!((answer.status.as_u16(), answer.body.len()), (200, 0));
}

#[tokio::test]
async fn the_month_in_progress_is_not_published() {
    use bus_backend::modules::open_data::model::{Punctuality, PunctualityKey};
    let bench = Bench::populated();
    bench
        .app
        .store(|s| {
            let key = PunctualityKey {
                month: "2026-12".into(),
                route_id: "tec:R1".into(),
                stop_id: "tec:B".into(),
                hour: 8,
            };
            s.add_punctuality(&[(key, Punctuality { passages: 9, delay_sum: 90, on_time: 9 })])
        })
        .await
        .unwrap();
    bus_backend::jobs::maintain(&bench.app).await.unwrap();
    assert_eq!(bench.get("/v1/open/datasets").await.expect(200)["items"], json!([]));
}

/// A full disk must be able to free itself, and personal data to disappear.
#[tokio::test]
async fn a_failing_step_does_not_stop_the_purges() {
    use bus_backend::core::clock::real_now;
    use bus_backend::core::time::{format_day, local_day};
    let bench = Bench::populated_with(&[("FEED_MODE", "live")]);
    // Neither the open data nor the history can be written.
    std::fs::write(bench.app.open_dir(), "in the way").unwrap();
    let old = local_day(bench.app.clock.now()) - 400;
    let detail = bench.app.config.recorded_dir().join("stats/detail");
    let detail = detail.join(format!("{}.bsd", format_day(old)));
    std::fs::write(&detail, "old").unwrap();
    let rows = |s: &bus_backend::core::database::Database| s.activity("someone");
    bench
        .app
        .store(|s| {
            let user = bus_backend::modules::accounts::model::User {
                id: "someone".into(),
                email: "someone@example.org".into(),
                password: String::new(),
                display_name: "Someone".into(),
                moderator: false,
                kind: bus_backend::modules::accounts::model::Kind::User,
                suspended_at: None,
                created_at: 0,
                terms_version: String::new(),
                terms_accepted_at: 0,
                gamification: true,
                trust: 1.0,
                language: bus_backend::modules::mail::model::Language::Fr,
                verified_at: None,
                session: None,
            };
            s.create_user(&user, 20_000, true)?;
            s.add_refresh_token(&[1], "someone", "f", real_now() - 1, real_now())
        })
        .await
        .unwrap();
    assert_eq!(bench.app.store(move |s| rows(s)).await.unwrap().sessions.len(), 1);

    let error = bus_backend::jobs::maintain(&bench.app).await.unwrap_err();
    assert!(error.to_string().contains("open data"), "{error}");
    assert!(!detail.exists(), "the statistics are purged");
    assert!(bench.app.store(move |s| rows(s)).await.unwrap().sessions.is_empty());
}

#[tokio::test]
async fn an_account_cannot_fill_the_disk_with_waiting_photos() {
    let bench = Bench::populated_with(&PHOTOS);
    let anna = bench.token("anna").await;
    for _ in 0..20 {
        upload(&bench, &anna).await.expect(201);
    }
    assert!(upload(&bench, &anna).await.status.is_client_error());
}

#[test]
fn the_database_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let bench = Bench::new();
    let mode = bench.dir.path().join("bus.db").metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0, "{mode:o}");
}
