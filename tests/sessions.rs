//! What belongs to a session leaves with it, and the owner of an account is never
//! disturbed by someone else.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::body::Body;
use axum::http::{Method, Request, header};
use bus_backend::core::clock::real_now;
use common::{Answer, Bench, passphrase};
use serde_json::{Value, json};

const PHONE: &str = "ExponentPushToken[abcdefghijklmnop]";
const OTHER_PHONE: &str = "ExponentPushToken[qrstuvwxyzabcdef]";

struct Session {
    access: String,
    refresh: String,
}

impl Session {
    fn of(answer: &Value) -> Self {
        let text = |name: &str| answer[name].as_str().unwrap().to_owned();
        Self { access: text("accessToken"), refresh: text("refreshToken") }
    }

    async fn open(bench: &Bench, name: &str) -> Self {
        let login = json!({"email": format!("{name}@example.org"), "password": passphrase(name)});
        Self::of(&bench.post("/v1/auth/login", login).await.expect(200))
    }

    async fn add_phone(&self, bench: &Bench, token: &str) {
        let phone = json!({"pushToken": token, "platform": "ios"});
        bench.post_as(&self.access, "/v1/me/devices", phone).await.expect(204);
    }

    async fn close(&self, bench: &Bench) {
        bench.post("/v1/auth/logout", json!({"refreshToken": self.refresh})).await.expect(204);
    }
}

async fn phones(bench: &Bench, user: &str) -> Vec<String> {
    let email = format!("{user}@example.org");
    let list = bench.app.store(move |s| {
        let user = s.user_by_email(&email)?.unwrap();
        s.devices(&user.id)
    });
    let mut list: Vec<String> = list.await.unwrap().into_iter().map(|d| d.push_token).collect();
    list.sort();
    list
}

/// A phone went on receiving the alerts of the account, hence the lines and hours
/// that its owner follows.
#[tokio::test]
async fn a_phone_leaves_with_its_session() {
    let bench = Bench::new();
    let first = Session::of(&bench.register("anna").await);
    let second = Session::open(&bench, "anna").await;
    first.add_phone(&bench, PHONE).await;
    second.add_phone(&bench, OTHER_PHONE).await;
    first.close(&bench).await;
    assert_eq!(phones(&bench, "anna").await, [OTHER_PHONE]);

    // A phone that signs in again follows its new session, not the old one.
    let third = Session::open(&bench, "anna").await;
    second.add_phone(&bench, PHONE).await;
    third.add_phone(&bench, PHONE).await;
    second.close(&bench).await;
    assert_eq!(phones(&bench, "anna").await, [PHONE]);

    // A renewed session is still the same one.
    let refresh = json!({"refreshToken": third.refresh});
    let renewed = Session::of(&bench.post("/v1/auth/refresh", refresh.clone()).await.expect(200));
    assert_eq!(phones(&bench, "anna").await, [PHONE]);
    // The old token again: stolen, hence everything is revoked.
    assert_eq!(bench.post("/v1/auth/refresh", refresh).await.status, 401);
    assert_eq!(bench.get_as(&renewed.access, "/v1/me").await.status, 401);
    assert!(phones(&bench, "anna").await.is_empty());
}

#[tokio::test]
async fn a_new_password_removes_every_phone() {
    let bench = Bench::new();
    let lost = Session::of(&bench.register("anna").await);
    lost.add_phone(&bench, PHONE).await;
    let own = Session::open(&bench, "anna").await;
    own.add_phone(&bench, OTHER_PHONE).await;
    let change =
        json!({"currentPassword": passphrase("anna"), "newPassword": passphrase("changed")});
    let answer = bench.call(Method::PATCH, "/v1/me", Some(&own.access), Some(change)).await;
    let own = Session::of(&answer.expect(200)["session"]);
    assert!(phones(&bench, "anna").await.is_empty());
    own.add_phone(&bench, OTHER_PHONE).await;
    assert_eq!(phones(&bench, "anna").await, [OTHER_PHONE]);
}

#[tokio::test]
async fn a_phone_leaves_with_a_session_that_is_too_old() {
    let bench = Bench::new();
    let session = Session::of(&bench.register("anna").await);
    session.add_phone(&bench, PHONE).await;
    let later = real_now() + 400 * 86_400;
    bench.app.store(move |s| s.purge_accounts(later, 0)).await.unwrap();
    assert!(phones(&bench, "anna").await.is_empty());
}

/// Two screens change two things: neither erases the other.
#[tokio::test]
async fn two_changes_of_an_account_do_not_undo_each_other() {
    let bench = Bench::new();
    let anna = bench.token("anna").await;
    for turn in 0..20 {
        let name = format!("Anna {turn}");
        let wants = turn % 2 == 0;
        let change = |body: Value| bench.call(Method::PATCH, "/v1/me", Some(&anna), Some(body));
        let (a, b) = tokio::join!(
            change(json!({"displayName": name})),
            change(json!({"gamification": wants}))
        );
        a.expect(200);
        b.expect(200);
        let me = bench.get_as(&anna, "/v1/me").await.expect(200);
        assert_eq!((&me["displayName"], &me["gamification"]), (&json!(name), &json!(wants)));
    }
}

async fn erase_from(bench: &Bench, address: &str, token: &str, password: &str) -> Answer {
    let request = Request::delete("/v1/me")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-forwarded-for", address)
        .body(Body::from(json!({"currentPassword": password}).to_string()));
    bench.send(request.unwrap()).await
}

/// Someone with a stolen access token tries passwords: the owner, elsewhere, still
/// has all the attempts.
#[tokio::test]
async fn a_thief_does_not_use_up_the_attempts_of_the_owner() {
    let bench = Bench::with(
        &[("TRUSTED_PROXIES", "1"), ("RATE_FACTOR", "1")],
        bus_backend::core::clock::Clock::Fixed(common::now()),
    );
    let anna = bench.token("anna").await;
    let guesses = async {
        let mut last = 0;
        for _ in 0..8 {
            last = erase_from(&bench, "192.0.2.1", &anna, "a wrong guess").await.status.as_u16();
        }
        last
    };
    assert_eq!(guesses.await, 429, "guesses are limited");
    let own = erase_from(&bench, "198.51.100.1", &anna, &passphrase("anna")).await;
    assert_eq!(own.status, 204);
}

/// The thief uses up the count of his session, which ends. The owner signs in again, and
/// his right password is taken at once.
#[tokio::test]
async fn the_owner_who_signs_in_again_has_attempts_of_his_own() {
    let bench = Bench::with(
        &[("TRUSTED_PROXIES", "1"), ("RATE_FACTOR", "1")],
        bus_backend::core::clock::Clock::Fixed(common::now()),
    );
    let stolen = bench.token("anna").await;
    let mut statuses = Vec::new();
    for n in 0..24 {
        let address = format!("192.0.2.{n}");
        statuses.push(erase_from(&bench, &address, &stolen, "a wrong guess").await.status.as_u16());
    }
    assert_eq!(statuses.iter().filter(|status| **status == 403).count(), 20);
    assert_eq!(statuses[20..], [401; 4], "the session is over");
    let body = json!({"email": "anna@example.org", "password": passphrase("anna")});
    let session = bench.post("/v1/auth/login", body).await.expect(200);
    let own = session["accessToken"].as_str().unwrap();
    let answer = erase_from(&bench, "198.51.100.1", own, &passphrase("anna")).await;
    assert_eq!(answer.status, 204, "{}", answer.code());
}
