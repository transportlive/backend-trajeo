//! What happens when the disk or the database refuses to write, or when two
//! requests write at the same time.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::Method;
use bus_backend::carriers::model::{Observation, RawTripUpdate};
use bus_backend::core::database::Database;
use bus_backend::testing::{DAY, line_timetable};
use common::{Bench, now, passphrase, picture, stored_files, upload};
use rusqlite::Connection;
use serde_json::{Value, json};

/// Runs a statement as another program would.
fn change_schema(bench: &Bench, sql: &str) {
    let db = Connection::open(bench.dir.path().join("bus.db")).unwrap();
    db.execute_batch(sql).unwrap();
}

#[tokio::test]
async fn a_photo_that_cannot_be_stored_is_not_a_bad_photo() {
    let bench = Bench::populated_with(&[("PHOTOS_ENABLED", "true")]);
    let anna = bench.token("anna").await;
    let dir = bench.app.photo_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::write(&dir, "in the way").unwrap();
    let refused = upload(&bench, &anna, &picture(), "2026-12").await;
    assert_eq!((refused.status.as_u16(), refused.code().as_str()), (500, "internal"));
    let mine = bench.get_as(&anna, "/v1/me/photos").await.expect(200);
    assert_eq!(mine["items"], json!([]), "nothing waits for a moderator");
    // The same photo is accepted once the disk answers again.
    std::fs::remove_file(&dir).unwrap();
    upload(&bench, &anna, &picture(), "2026-12").await.expect(201);
    assert_eq!(stored_files(&bench), 2);
}

#[tokio::test]
async fn refused_punctuality_counters_are_kept_for_the_next_time() {
    let bench = Bench::new();
    let observed = Observation { sequence: 2, delay: 60, time: now() - 60 };
    let update = RawTripUpdate {
        trip_id: "tec:1-A".into(),
        day: DAY,
        observations: vec![observed],
        ..RawTripUpdate::default()
    };
    let book = &bench.app.punctuality;
    // The first feed after a start is not counted.
    book.observe("tec", &line_timetable(), &[], now());
    book.observe("tec", &line_timetable(), &[update], now());
    let store = Database::open(&bench.dir.path().join("bus.db")).unwrap();
    change_schema(&bench, "ALTER TABLE punctuality RENAME TO away");
    assert!(book.flush(&store).is_err());
    assert!(book.flush(&store).is_err());
    change_schema(&bench, "ALTER TABLE away RENAME TO punctuality");
    book.flush(&store).unwrap();
    book.flush(&store).unwrap();
    let month = store.punctuality_months().unwrap().remove(0);
    let mut csv = Vec::new();
    assert_eq!(store.export_punctuality(&month, 1, &mut csv).unwrap(), 1);
    let csv = String::from_utf8(csv).unwrap();
    assert!(csv.contains(",8,5,60,"), "counted once: {csv}");
}

/// The name, the address and the password change together or not at all.
#[tokio::test]
async fn a_refused_profile_change_changes_nothing() {
    let bench = Bench::new();
    let anna = bench.token("anna").await;
    bench.token("bob").await;
    let body = json!({
        "displayName": "Someone else",
        "gamification": false,
        "email": "bob@example.org",
        "currentPassword": passphrase("anna"),
        "newPassword": passphrase("changed"),
    });
    let refused = bench.call(Method::PATCH, "/v1/me", Some(&anna), Some(body)).await;
    assert_eq!(refused.code(), "email_taken");
    let me = bench.get_as(&anna, "/v1/me").await.expect(200);
    assert_eq!(
        (&me["displayName"], &me["gamification"], &me["email"]),
        (&json!("anna"), &json!(true), &json!("anna@example.org"))
    );
    let login = json!({"email": "anna@example.org", "password": passphrase("anna")});
    bench.post("/v1/auth/login", login).await.expect(200);
}

/// All the requests at once.
async fn together(bench: &Bench, token: &str, calls: Vec<(Method, String, Value)>) -> [usize; 2] {
    let calls = calls.into_iter().map(|(method, path, body)| {
        let (router, token) = (bench.router.clone(), token.to_owned());
        tokio::spawn(async move {
            let request = axum::http::Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::from(body.to_string()))
                .unwrap();
            tower::ServiceExt::oneshot(router, request).await.unwrap().status().as_u16()
        })
    });
    let mut counts = [0, 0];
    for call in calls.collect::<Vec<_>>() {
        match call.await.unwrap() {
            200 | 204 => counts[0] += 1,
            409 => counts[1] += 1,
            other => panic!("{other}"),
        }
    }
    counts
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn limits_hold_for_simultaneous_requests() {
    let bench = Bench::populated();
    let anna = bench.token("anna").await;
    let phone =
        |i: usize| json!({"pushToken": format!("ExponentPushToken[{i:022}]"), "platform": "ios"});
    let phones = (0..30).map(|i| (Method::POST, "/v1/me/devices".to_owned(), phone(i)));
    assert_eq!(together(&bench, &anna, phones.collect()).await, [10, 20]);
    // A phone that is already there may come back.
    let known = (0..30).map(|i| (Method::POST, "/v1/me/devices".to_owned(), phone(i)));
    assert_eq!(together(&bench, &anna, known.collect()).await, [10, 20]);
}
