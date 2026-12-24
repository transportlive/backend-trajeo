//! Accounts, favourites, notifications, reports, photos.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, header};
use bus_backend::time::local_day;
use common::{Answer, Bench, now, passphrase, registration};
use serde_json::{Value, json};

#[tokio::test]
async fn registration_rules() {
    let bench = Bench::new();
    let session = bench.register("anna").await;
    assert_eq!(session["user"]["role"], "user");
    assert_eq!(session["expiresIn"], 900);
    assert!(session["user"].get("birthDate").is_none());
    assert!(session["user"].get("password").is_none());
    let cases = [
        ("email", "anna@example.org", "email_taken"),
        ("email", "ANNA@example.org", "email_taken"),
        ("birthDate", "2020-01-01", "underage"),
        ("birthDate", "yesterday", "bad_request"),
        ("termsVersion", "old", "terms_required"),
        ("password", "short", "weak_password"),
    ];
    for (key, value, code) in cases {
        let mut body = registration("bob");
        body[key] = json!(value);
        assert_eq!(bench.post("/v1/auth/register", body).await.code(), code, "{key}={value}");
    }
}

#[tokio::test]
async fn sessions_rotate_and_reuse_revokes_them() {
    let bench = Bench::new();
    let session = bench.register("anna").await;
    let refresh = |token: &Value| bench.post("/v1/auth/refresh", json!({"refreshToken": token}));
    let first = session["refreshToken"].clone();
    let second = refresh(&first).await.expect(200)["refreshToken"].clone();
    let third = refresh(&second).await.expect(200)["refreshToken"].clone();
    // Someone replays an old token: the whole session ends.
    assert_eq!(refresh(&first).await.code(), "unauthorized");
    assert_eq!(refresh(&third).await.code(), "unauthorized");

    let good = json!({"email": "Anna@example.org", "password": passphrase("anna")});
    let session = bench.post("/v1/auth/login", good).await.expect(200);
    let token = json!({"refreshToken": session["refreshToken"]});
    bench.post("/v1/auth/logout", token.clone()).await.expect(204);
    assert_eq!(bench.post("/v1/auth/refresh", token).await.code(), "unauthorized");
    for email in ["anna@example.org", "nobody@example.org"] {
        let body = json!({"email": email, "password": passphrase("wrong")});
        let answer = bench.post("/v1/auth/login", body).await;
        assert_eq!((answer.status.as_u16(), answer.code().as_str()), (401, "invalid_credentials"));
    }
}

#[tokio::test]
async fn profile_password_export_and_deletion() {
    let bench = Bench::new();
    let session = bench.register("anna").await;
    let token = session["accessToken"].as_str().unwrap();
    let me = |method: Method, body: Option<Value>| bench.call(method, "/v1/me", Some(token), body);
    let patch = json!({"displayName": "Anna B", "gamification": false});
    let user = me(Method::PATCH, Some(patch)).await.expect(200);
    assert_eq!((&user["displayName"], &user["gamification"]), (&json!("Anna B"), &json!(false)));

    let change =
        |current: String| json!({"currentPassword": current, "newPassword": passphrase("new")});
    let wrong = me(Method::PATCH, Some(change(passphrase("wrong")))).await;
    assert_eq!(wrong.code(), "invalid_credentials");
    let changed = me(Method::PATCH, Some(change(passphrase("anna")))).await.expect(200);
    let old = json!({"refreshToken": session["refreshToken"]});
    assert_eq!(bench.post("/v1/auth/refresh", old).await.code(), "unauthorized");

    assert_eq!(me(Method::GET, None).await.code(), "unauthorized", "the old session is over");
    let token = changed["session"]["accessToken"].as_str().unwrap();
    let me = |method: Method, body: Option<Value>| bench.call(method, "/v1/me", Some(token), body);
    let export = bench.get_as(token, "/v1/me/export").await;
    assert_eq!(export.headers[header::CACHE_CONTROL], "no-store");
    let export = export.expect(200);
    assert_eq!(export["user"]["email"], "anna@example.org");
    assert!(!export.to_string().contains("argon2"));

    let confirmation = |name: &str| Some(json!({"currentPassword": passphrase(name)}));
    assert_eq!(me(Method::DELETE, confirmation("wrong")).await.code(), "invalid_credentials");
    me(Method::DELETE, confirmation("new")).await.expect(204);
    // The access token has not expired, but the account is gone.
    assert_eq!(me(Method::GET, None).await.code(), "unauthorized");
    let login = json!({"email": "anna@example.org", "password": passphrase("new")});
    assert_eq!(bench.post("/v1/auth/login", login).await.code(), "invalid_credentials");
}

#[tokio::test]
async fn favourites_belong_to_their_user() {
    let bench = Bench::new();
    let (anna, bob) = (bench.token("anna").await, bench.token("bob").await);
    let path = "/v1/me/favorites/route/R1";
    let put =
        |path: &'static str, body: Value| bench.call(Method::PUT, path, Some(&anna), Some(body));
    let notify =
        json!({"alerts": true, "delayMinutes": 5, "days": [1, 3], "from": "07:00", "to": "09:30"});
    let saved = put(path, json!({"notify": notify})).await.expect(200);
    assert_eq!(saved["notify"], notify);
    let list = bench.get_as(&anna, "/v1/me/favorites").await.expect(200);
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert_eq!(bench.get_as(&bob, "/v1/me/favorites").await.expect(200)["items"], json!([]));
    bench.call(Method::DELETE, path, Some(&bob), None).await.expect(204);
    bench.get_as(&anna, path).await.expect(200);

    assert_eq!(put(path, json!({"notify": {"days": [8]}})).await.code(), "bad_request");
    assert_eq!(put("/v1/me/favorites/route/zzz", json!({})).await.code(), "not_found");
    bench.call(Method::DELETE, path, Some(&anna), None).await.expect(204);
    assert_eq!(bench.get_as(&anna, path).await.code(), "not_found");
}

#[tokio::test]
async fn notifications_are_sent_once() {
    let bench = Bench::populated();
    let anna = bench.token("anna").await;
    let notify = json!({"notify": {"alerts": true}});
    let path = "/v1/me/favorites/route/R1";
    bench.call(Method::PUT, path, Some(&anna), Some(notify)).await.expect(200);
    bus_backend::notify::tick(&bench.app).await.unwrap();
    assert!(bench.outbox.0.lock().unwrap().is_empty(), "no device yet");

    let device = |token: &str| json!({"pushToken": token, "platform": "ios"});
    let phone = device("ExponentPushToken[abcdefghijklmnop]");
    bench.post_as(&anna, "/v1/me/devices", phone.clone()).await.expect(204);
    let bad = device("https://evil.example");
    assert_eq!(bench.post_as(&anna, "/v1/me/devices", bad).await.code(), "bad_request");
    for _ in 0..2 {
        bus_backend::notify::tick(&bench.app).await.unwrap();
    }
    // One cancelled trip (08:30, within the hour) and one alert, not repeated.
    let mut titles: Vec<String> =
        bench.outbox.0.lock().unwrap().iter().map(|m| m.title.clone()).collect();
    titles.sort();
    assert_eq!(titles, ["Ligne 1 : départ de 08:30 supprimé", "Navibee : alerte sur vos suivis"]);
    bench.call(Method::DELETE, "/v1/me/devices", Some(&anna), Some(phone)).await.expect(204);
}

fn report(handle: u64, level: u8, position: Option<(f64, f64)>) -> Value {
    let mut body = json!({"vehicleHandle": handle, "level": level});
    if let Some((lat, lon)) = position {
        body["lat"] = json!(lat);
        body["lon"] = json!(lon);
    }
    body
}

const REPORTS: &str = "/v1/reports/crowding";
const ON_BOARD: Option<(f64, f64)> = Some((50.0, 4.0141));

#[tokio::test]
async fn crowding_reports() {
    let mut bench = Bench::populated();
    let handle = bench.handle("1-A").await;
    let anna = bench.token("anna").await;
    let first = bench.post_as(&anna, REPORTS, report(handle, 3, ON_BOARD)).await.expect(200);
    // "Full" waits for a second, independent rider.
    assert_eq!((&first["crowding"]["level"], &first["positionChecked"]), (&json!(2), &json!(true)));
    assert_eq!(first["crowding"]["fullToConfirm"], true);
    // Voting again changes the vote, it does not add one.
    let again = bench.post_as(&anna, REPORTS, report(handle, 2, ON_BOARD)).await.expect(200);
    assert_eq!(
        (&again["crowding"]["level"], &again["crowding"]["reports"]),
        (&json!(2), &json!(1))
    );

    let far = report(handle, 3, Some((50.4, 4.4)));
    assert_eq!(bench.post_as(&anna, REPORTS, far).await.code(), "too_far");
    assert_eq!(bench.post(REPORTS, report(handle, 3, None)).await.code(), "bad_request");
    assert_eq!(bench.post(REPORTS, report(1, 3, None)).await.code(), "no_vehicle");
    assert_eq!(bench.post(REPORTS, report(handle, 9, None)).await.code(), "bad_request");

    // An anonymous report weighs less than a located one with an account.
    let request = Request::post(REPORTS)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-device-id", "3f0c7b52-0000-4000-8000-000000000001")
        .body(Body::from(report(handle, 3, None).to_string()))
        .unwrap();
    assert_eq!(bench.send(request).await.expect(200)["crowding"]["level"], 2);

    // The level reaches the map with the next refresh.
    bench.positions(4.015, now() + 15);
    let detail = bench.get(&format!("/v1/vehicles/{handle}")).await.expect(200);
    assert_eq!(detail["crowding"]["level"], 2);
    let list = bench.get("/v1/vehicles?routes=R1").await.expect(200);
    assert_eq!(list["items"][0]["crowding"], 2);
}

#[tokio::test]
async fn points_come_the_next_morning() {
    use bus_backend::store::Store;
    let bench = Bench::populated();
    let handle = bench.handle("1-A").await;
    let tokens = [bench.token("anna").await, bench.token("bob").await];
    for token in &tokens {
        bench.post_as(token, REPORTS, report(handle, 1, ON_BOARD)).await.expect(200);
    }
    bus_backend::jobs::settle_points(&bench.app).await.unwrap();
    let today = bench.get_as(&tokens[0], "/v1/me/progress").await.expect(200);
    assert_eq!(today["points"], 0, "not on the same day");

    // Same database, the day after.
    let path = bench.dir.path().join("bus.db");
    let store = bus_backend::store::sqlite::SqliteStore::open(&path).unwrap();
    let tomorrow = local_day(now()) + 1;
    let reports = store.reports_before(tomorrow).unwrap();
    let (credits, pairs) = bus_backend::progress::settle(
        &reports,
        &[],
        &reports.iter().map(|r| r.user_id.clone()).collect(),
    );
    store.settle(&credits, &pairs, tomorrow).unwrap();
    for token in &tokens {
        let progress = bench.get_as(token, "/v1/me/progress").await.expect(200);
        assert_eq!((&progress["points"], &progress["level"]), (&json!(5), &json!("passenger")));
        assert_eq!(progress["nextLevelAt"], 40);
    }
    assert!(store.reports_before(tomorrow).unwrap().is_empty(), "settled reports are deleted");
}

fn picture() -> Vec<u8> {
    let image = image::RgbImage::from_fn(800, 600, |x, y| image::Rgb([x as u8, y as u8, 90]));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

async fn upload(bench: &Bench, token: &str, image: &[u8], license: &str) -> Answer {
    let mut body = Vec::new();
    let fields = [("routeId", "R1"), ("vehicleModel", "Citaro"), ("licenseVersion", license)];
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

fn stored_files(bench: &Bench) -> usize {
    std::fs::read_dir(bench.dir.path().join("photos")).unwrap().count()
}

#[tokio::test]
async fn photos_are_off_by_default() {
    let bench = Bench::populated();
    let anna = bench.token("anna").await;
    assert_eq!(bench.get("/v1/photos").await.code(), "feature_disabled");
    assert_eq!(upload(&bench, &anna, &picture(), "2026-12").await.code(), "feature_disabled");
}

#[tokio::test]
async fn photo_life_cycle() {
    let bench = Bench::populated_with(&[("PHOTOS_ENABLED", "true"), ("PHOTO_DELAY_HOURS", "0")]);
    let (anna, bob) = (bench.token("anna").await, bench.token("bob").await);
    let judge = bench.register("judge").await;
    let judge_id = judge["user"]["id"].as_str().unwrap().to_owned();
    bench.app.store(move |s| s.set_moderator(&judge_id, true)).await.unwrap();
    let judge = judge["accessToken"].as_str().unwrap().to_owned();

    assert_eq!(upload(&bench, &anna, b"<html>", "2026-12").await.code(), "unsupported_media");
    assert_eq!(upload(&bench, &anna, &picture(), "old").await.code(), "terms_required");
    let huge = vec![0; 6 << 20];
    assert_eq!(upload(&bench, &anna, &huge, "2026-12").await.code(), "payload_too_large");
    let photo = upload(&bench, &anna, &picture(), "2026-12").await.expect(201);
    let id = photo["id"].as_str().unwrap();
    let image = format!("/v1/photos/{id}/320.webp");

    // Pending: invisible to the public, visible to its author and moderators.
    assert_eq!(bench.get(&image).await.code(), "not_found");
    assert_eq!(bench.get("/v1/photos").await.expect(200)["items"], json!([]));
    let mine = bench.get_as(&anna, "/v1/me/photos").await.expect(200);
    assert_eq!(mine["items"][0]["status"], "pending");
    let queue_path = "/v1/moderation/photos";
    assert_eq!(bench.get_as(&bob, queue_path).await.code(), "forbidden");
    let queue = bench.get_as(&judge, queue_path).await.expect(200);
    let preview = queue["items"][0]["thumbUrl"].as_str().unwrap();
    assert_eq!(bench.get_as(&judge, preview).await.status, 200);
    assert_eq!(bench.get_as(&anna, preview).await.code(), "forbidden");

    let decision = format!("{queue_path}/{id}");
    let no_reason = json!({"decision": "reject"});
    assert_eq!(bench.post_as(&judge, &decision, no_reason).await.code(), "bad_request");
    let approve = json!({"decision": "approve",
        "blur": [{"x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}]});
    bench.post_as(&judge, &decision, approve.clone()).await.expect(200);
    assert_eq!(bench.post_as(&judge, &decision, approve).await.code(), "conflict");

    let answer = bench.get(&image).await;
    assert_eq!(answer.headers[header::CONTENT_TYPE], "image/webp");
    assert_eq!(&answer.body[8..12], b"WEBP");
    let list = bench.get("/v1/photos?routeId=R1&vehicleModel=Citaro").await.expect(200);
    assert_eq!(list["items"][0]["credit"], "anna");
    assert!(list["items"][0].get("createdAt").is_none(), "only the month is public");

    // Someone reports it; the moderator removes it; the files are gone.
    let flag = json!({"reason": "privacy", "explanation": "My face", "goodFaith": true});
    let notice = bench.post(&format!("/v1/photos/{id}/flag"), flag).await.expect(201);
    let notice = notice["noticeId"].as_str().unwrap();
    let followed = format!("/v1/notices/{notice}");
    assert_eq!(bench.get(&followed).await.expect(200)["status"], "open");
    let open = bench.get_as(&judge, "/v1/moderation/notices").await.expect(200);
    assert_eq!(open["items"].as_array().unwrap().len(), 1);
    let remove = json!({"decision": "remove", "reason": "A person can be recognised"});
    bench.post_as(&judge, &format!("/v1/moderation/notices/{notice}"), remove).await.expect(200);
    assert_eq!(bench.get(&image).await.code(), "not_found");
    assert_eq!(stored_files(&bench), 0);
    let decided = bench.get(&followed).await.expect(200);
    assert_eq!((&decided["status"], &decided["decision"]), (&json!("decided"), &json!("remove")));
}

#[tokio::test]
async fn photos_can_be_deleted_by_their_author_only() {
    let bench = Bench::populated_with(&[("PHOTOS_ENABLED", "true")]);
    let (anna, bob) = (bench.token("anna").await, bench.token("bob").await);
    let photo = upload(&bench, &anna, &picture(), "2026-12").await.expect(201);
    let path = format!("/v1/photos/{}", photo["id"].as_str().unwrap());
    assert_eq!(bench.call(Method::DELETE, &path, Some(&bob), None).await.code(), "not_found");
    bench.call(Method::DELETE, &path, Some(&anna), None).await.expect(204);
    assert_eq!(stored_files(&bench), 0);
    // Deleting the account deletes the photos too.
    upload(&bench, &anna, &picture(), "2026-12").await.expect(201);
    let confirmation = json!({"currentPassword": passphrase("anna")});
    bench.call(Method::DELETE, "/v1/me", Some(&anna), Some(confirmation)).await.expect(204);
    assert_eq!(stored_files(&bench), 0);
}

#[tokio::test]
async fn the_export_holds_every_kind_of_data_kept_about_a_user() {
    let bench = Bench::populated();
    let handle = bench.handle("1-A").await;
    let anna = bench.token("anna").await;
    let put = |path, body| bench.call(Method::PUT, path, Some(anna.as_str()), Some(body));
    let notify = json!({"notify": {"alerts": true, "delayMinutes": 1}});
    put("/v1/me/favorites/route/R1", notify).await.expect(200);
    let device = json!({"pushToken": "ExponentPushToken[abcdefghijklmnop]", "platform": "ios"});
    bench.post_as(&anna, "/v1/me/devices", device).await.expect(204);
    bench.post_as(&anna, REPORTS, report(handle, 1, ON_BOARD)).await.expect(200);
    bus_backend::notify::tick(&bench.app).await.unwrap();
    save_places(&bench, &anna, "home").await;
    let export = bench.get_as(&anna, "/v1/me/export").await.expect(200);
    for list in [
        "favorites",
        "devices",
        "pendingReports",
        "notifications",
        "sessions",
        "zones",
        "commutes",
        "dashboard",
    ] {
        let items = export[list].as_array().unwrap_or_else(|| panic!("no {list}"));
        assert!(!items.is_empty(), "{list}");
    }
    assert!(export["recentConfirmations"].is_array());
    assert!(export["lastActiveDate"].is_string());
    // What gives access to the account is not in the file.
    assert!(!export.to_string().contains("hash"));
}

/// A zone, a commute and a dashboard.
async fn save_places(bench: &Bench, token: &str, name: &str) {
    let zone = json!({"name": name, "center": {"lat": 50.0, "lon": 4.0}, "radiusMeters": 300});
    bench.post_as(token, "/v1/me/zones", zone).await.expect(201);
    let commute = json!({
        "name": name, "fromStopId": "A", "toStopId": "D", "days": [1], "between": ["07:00", "09:00"],
    });
    bench.post_as(token, "/v1/me/commutes", commute).await.expect(201);
    let widgets = json!({"widgets": [{"id": name, "type": "contributions", "params": {}}]});
    bench.call(Method::PUT, "/v1/me/dashboard", Some(token), Some(widgets)).await.expect(200);
}

/// Looks for a text in every file that the service keeps.
fn files_with(dir: &std::path::Path, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            found.extend(files_with(&entry.path(), text));
        } else {
            let bytes = std::fs::read(entry.path()).unwrap();
            if bytes.windows(text.len()).any(|w| w == text.as_bytes()) {
                found.push(entry.path().display().to_string());
            }
        }
    }
    found
}

#[tokio::test]
async fn a_deleted_account_leaves_no_trace() {
    let bench = Bench::populated_with(&[("PHOTOS_ENABLED", "true")]);
    let handle = bench.handle("1-A").await;
    let session = bench.register("annabelle").await;
    let anna = session["accessToken"].as_str().unwrap().to_owned();
    let id = session["user"]["id"].as_str().unwrap().to_owned();
    let notify = json!({"notify": {"alerts": true, "delayMinutes": 1}});
    bench
        .call(Method::PUT, "/v1/me/favorites/route/R1", Some(&anna), Some(notify))
        .await
        .expect(200);
    let push = "ExponentPushToken[abcdefghijklmnop]";
    let device = json!({"pushToken": push, "platform": "ios"});
    bench.post_as(&anna, "/v1/me/devices", device).await.expect(204);
    bench.post_as(&anna, REPORTS, report(handle, 1, ON_BOARD)).await.expect(200);
    bus_backend::notify::tick(&bench.app).await.unwrap();
    let photo = upload(&bench, &anna, &picture(), "2026-12").await.expect(201);
    save_places(&bench, &anna, "summerhouse").await;
    let texts = [id.as_str(), "annabelle", "summerhouse", push, photo["id"].as_str().unwrap()];
    for text in texts {
        assert!(!files_with(bench.dir.path(), text).is_empty(), "{text} should be there first");
    }
    let confirmation = json!({"currentPassword": passphrase("annabelle")});
    bench.call(Method::DELETE, "/v1/me", Some(&anna), Some(confirmation)).await.expect(204);
    for text in texts {
        assert_eq!(files_with(bench.dir.path(), text), [""; 0], "{text}");
    }
    assert_eq!(stored_files(&bench), 0);
}

#[tokio::test]
async fn an_email_change_needs_the_password_and_a_free_address() {
    let bench = Bench::new();
    let anna = bench.token("anna").await;
    bench.token("bob").await;
    let change = |email: &str, password: &str| {
        let body = json!({"email": email, "currentPassword": passphrase(password)});
        let token = anna.clone();
        let bench = &bench;
        async move { bench.call(Method::PATCH, "/v1/me", Some(&token), Some(body)).await }
    };
    assert_eq!(change("new@example.org", "wrong").await.code(), "invalid_credentials");
    assert_eq!(change("bob@example.org", "anna").await.code(), "email_taken");
    assert_eq!(change("nowhere", "anna").await.code(), "bad_request");
    assert_eq!(change("New@example.org", "anna").await.expect(200)["email"], "new@example.org");
    let login = json!({"email": "new@example.org", "password": passphrase("anna")});
    bench.post("/v1/auth/login", login).await.expect(200);
}

#[tokio::test]
async fn notification_windows_repeats_and_retries() {
    use std::sync::atomic::Ordering;
    let bench = Bench::populated();
    let anna = bench.token("anna").await;
    let device = json!({"pushToken": "ExponentPushToken[abcdefghijklmnop]", "platform": "ios"});
    bench.post_as(&anna, "/v1/me/devices", device).await.expect(204);
    let sent = || bench.outbox.0.lock().unwrap().len();
    // It is Wednesday 08:03. Windows that are closed, then one that is open.
    let windows = [
        (json!([3]), "08:04", "09:00", 0),
        (json!([3]), "07:00", "08:03", 0),
        (json!([2, 4]), "08:00", "09:00", 0),
        (json!([2]), "09:00", "08:04", 2),
    ];
    for (days, from, to, expected) in windows {
        let notify = json!({"alerts": true, "days": days, "from": from, "to": to});
        let body = Some(json!({"notify": notify}));
        bench.call(Method::PUT, "/v1/me/favorites/route/R1", Some(&anna), body).await.expect(200);
        // While the service is down nothing is lost, then nothing is repeated.
        for (down, count) in [(true, 0), (false, expected), (false, expected)] {
            bench.outbox.1.store(down, Ordering::Relaxed);
            bus_backend::notify::tick(&bench.app).await.unwrap();
            assert_eq!(sent(), count, "{from} to {to}, down: {down}");
        }
    }
    // The same events through a stop: already known.
    let body = Some(json!({"notify": {"alerts": true}}));
    bench.call(Method::PUT, "/v1/me/favorites/stop/s-b", Some(&anna), body).await.expect(200);
    bus_backend::notify::tick(&bench.app).await.unwrap();
    assert_eq!(sent(), 2);
}

/// Accounts created today can neither earn together nor silence anyone.
#[tokio::test]
async fn new_accounts_earn_nothing_together() {
    use bus_backend::store::Store;
    let bench = Bench::populated();
    let handle = bench.handle("1-A").await;
    for name in ["fake1", "fake2", "fake3"] {
        let token = bench.token(name).await;
        bench.post_as(&token, REPORTS, report(handle, 1, ON_BOARD)).await.expect(200);
    }
    let path = bench.dir.path().join("bus.db");
    let store = bus_backend::store::sqlite::SqliteStore::open(&path).unwrap();
    let reports = store.reports_before(local_day(now()) + 1).unwrap();
    assert_eq!(reports.len(), 3);
    let (credits, pairs) = bus_backend::progress::settle(&reports, &[], &Default::default());
    assert!(credits.is_empty() && pairs.is_empty());
}

#[tokio::test]
async fn reports_are_limited_per_account() {
    let clock = bus_backend::clock::Clock::Fixed(now());
    let mut bench = Bench::with(&[("RATE_FACTOR", "1")], clock);
    bench.positions(4.014, now());
    let handle = bench.handle("1-A").await;
    let anna = bench.token("anna").await;
    for _ in 0..6 {
        bench.post_as(&anna, REPORTS, report(handle, 3, ON_BOARD)).await.expect(200);
    }
    let answer = bench.post_as(&anna, REPORTS, report(handle, 3, ON_BOARD)).await;
    assert_eq!(answer.code(), "rate_limited");
    // Another rider behind the same address is not concerned.
    let bob = bench.token("bob").await;
    let both = bench.post_as(&bob, REPORTS, report(handle, 3, ON_BOARD)).await.expect(200);
    assert_eq!(both["crowding"]["fullToConfirm"], true, "two accounts of today, one network");
}
