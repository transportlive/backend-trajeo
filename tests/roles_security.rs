//! What a stolen session, a suspended admin or a crowd of accounts cannot do. Each
//! test is a finding of the security review of the kinds of accounts.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::process::Command;

use axum::body::Body;
use axum::http::{Method, Request, header};
use bus_backend::core::clock::Clock;
use bus_backend::core::database::StoreError;
use bus_backend::jobs;
use bus_backend::modules::accounts::model::{Act, Acted, Kind};
use bus_backend::modules::api_tokens::model::ApiToken;
use common::people::{Person, person, request, why};
use common::{Answer, Bench, now, passphrase, registration};
use serde_json::{Value, json};

const ASK: &str = "/v1/me/administration-request";

/// With the limits of a real server, behind its proxy.
fn strict() -> Bench {
    let settings = [("TRUSTED_PROXIES", "1"), ("RATE_FACTOR", "1")];
    Bench::with(&settings, Clock::Fixed(now()))
}

async fn from(
    bench: &Bench,
    address: &str,
    method: Method,
    path: &str,
    token: &str,
    body: Value,
) -> Answer {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-forwarded-for", address)
        .body(Body::from(body.to_string()));
    bench.send(request.unwrap()).await
}

async fn ask(bench: &Bench, person: &Person) {
    bench.call(Method::PUT, ASK, Some(&person.token), Some(request())).await.expect(200);
}

async fn waiting(bench: &Bench, boss: &Person) -> Value {
    bench.get_as(&boss.token, "/v1/admin/requests?state=new").await.expect(200)
}

async fn kind_of(bench: &Bench, person: &Person) -> Value {
    bench.get_as(&person.token, "/v1/me").await.expect(200)["kind"].clone()
}

async fn sign_in(bench: &Bench, name: &str) -> Answer {
    let body = json!({"email": format!("{name}@example.org"), "password": passphrase(name)});
    bench.post("/v1/auth/login", body).await
}

/// M1.
#[tokio::test]
async fn a_session_alone_gives_no_kind_and_lifts_no_suspension() {
    let bench = Bench::new();
    let boss = person(&bench, "boss", Kind::Admin).await;
    let thief = person(&bench, "thief", Kind::User).await;
    ask(&bench, &thief).await;
    let id = waiting(&bench, &boss).await["items"][0]["requestId"].clone();
    let path = format!("/v1/admin/requests/{}", thief.id);
    let mut body = json!({"decision": "accepted", "requestId": id});
    assert_eq!(bench.post_as(&boss.token, &path, body.clone()).await.code(), "invalid_credentials");
    assert_eq!(kind_of(&bench, &thief).await, "user");
    body["currentPassword"] = json!(passphrase("boss"));
    bench.post_as(&boss.token, &path, body).await.expect(204);
    assert_eq!(kind_of(&bench, &thief).await, "administration");

    let path = format!("/v1/admin/accounts/{}/suspension", thief.id);
    let call = |method, body| bench.call(method, &path, Some(&boss.token), Some(body));
    call(Method::PUT, why("boss")).await.expect(200);
    assert_eq!(call(Method::DELETE, json!({})).await.code(), "invalid_credentials");
    assert_eq!(sign_in(&bench, "thief").await.code(), "suspended");
    call(Method::DELETE, why("boss")).await.expect(200);
    sign_in(&bench, "thief").await.expect(200);
}

/// M2. Guesses from a hundred addresses are counted together, and written down.
#[tokio::test]
async fn guesses_in_a_session_are_counted_from_everywhere() {
    let bench = strict();
    let boss = person(&bench, "boss", Kind::Admin).await;
    let anna = person(&bench, "anna", Kind::User).await;
    let path = format!("/v1/admin/accounts/{}/suspension", anna.id);
    let wrong = json!({"reason": "x", "currentPassword": passphrase("wrong")});
    let mut statuses = Vec::new();
    for i in 0..60 {
        let address = format!("192.0.2.{i}");
        let answer = from(&bench, &address, Method::PUT, &path, &boss.token, wrong.clone()).await;
        statuses.push(answer.status.as_u16());
    }
    let count = |status| statuses.iter().filter(|s| **s == status).count();
    assert_eq!(count(403), 20, "{statuses:?}");
    // That session is over, the others and the way in are not.
    assert_eq!(statuses.last(), Some(&401));
    let token = sign_in(&bench, "boss").await.expect(200)["accessToken"].clone();
    let log = bench.get_as(token.as_str().unwrap(), "/v1/admin/log?limit=100").await.expect(200);
    let lines = log["items"].as_array().unwrap();
    let refused = lines.iter().filter(|line| line["action"] == "password:refused");
    assert_eq!(refused.count(), 20);
}

/// L1. The person changes the request after the admin read it.
#[tokio::test]
async fn an_answer_is_for_the_request_that_was_read() {
    let bench = Bench::new();
    let boss = person(&bench, "boss", Kind::Admin).await;
    let town = person(&bench, "town", Kind::User).await;
    ask(&bench, &town).await;
    let read = waiting(&bench, &boss).await["items"][0]["requestId"].clone();
    bench.call(Method::DELETE, ASK, Some(&town.token), None).await.expect(204);
    ask(&bench, &town).await;
    let path = format!("/v1/admin/requests/{}", town.id);
    let body = |id: &Value| json!({"decision": "accepted", "requestId": id, "currentPassword": passphrase("boss")});
    let answer = bench.post_as(&boss.token, &path, body(&read)).await;
    assert_eq!((answer.status.as_u16(), &*answer.code()), (409, "request_changed"));
    assert_eq!(kind_of(&bench, &town).await, "user");
    let read = waiting(&bench, &boss).await["items"][0]["requestId"].clone();
    bench.post_as(&boss.token, &path, body(&read)).await.expect(204);
}

/// L2. The account was read before the suspension, and the session comes after.
#[tokio::test]
async fn nothing_opens_for_an_account_suspended_meanwhile() {
    let bench = Bench::new();
    let anna = person(&bench, "anna", Kind::User).await;
    bench.sql("UPDATE users SET suspended_at = 1 WHERE id = ?1", [&anna.id]);
    let work = move |s: &bus_backend::core::database::Database| {
        // Whether it answers `false` or nothing at all, no row must stay.
        let _ = s.add_refresh_token(b"late", &anna.id, "late", i64::MAX, 0)?;
        let token = ApiToken {
            id: "late".into(),
            name: "late".into(),
            prefix: String::new(),
            created_at: 0,
            expires_at: i64::MAX,
            last_used: None,
        };
        Ok((s.activity(&anna.id)?, s.add_api_token(&anna.id, b"late", &token)?))
    };
    let (activity, has_token) = bench.app.store(work).await.unwrap();
    assert!(!activity.sessions.contains(&i64::MAX), "a session");
    assert!(!has_token, "an API token");
}

/// L3. The request was let in while he was still an admin.
#[tokio::test]
async fn a_suspended_admin_finishes_nothing() {
    let bench = Bench::new();
    let late = person(&bench, "late", Kind::Admin).await;
    person(&bench, "boss", Kind::Admin).await;
    let anna = person(&bench, "anna", Kind::User).await;
    ask(&bench, &anna).await;
    bench.sql("UPDATE users SET suspended_at = 1 WHERE id = ?1", [&late.id]);
    let act = Act { at: 5, admin: late.id.clone(), reason: "x".into() };
    let id = anna.id.clone();
    let done = bench.app.store(move |s| s.suspend(&id, &act)).await.unwrap();
    assert_ne!(done, Acted::Done);
    let log: Result<_, StoreError> = bench.app.store(|s| s.admin_log(None, (0, 100))).await;
    assert!(log.unwrap().iter().all(|line| line.admin != late.id));
    bench.get_as(&anna.token, "/v1/me").await.expect(200);
}

/// L4. The name of an act is the one of that day, and admins do not touch each other.
#[tokio::test]
async fn an_admin_neither_hides_nor_removes_another() {
    let bench = Bench::new();
    let one = person(&bench, "one", Kind::Admin).await;
    let two = person(&bench, "two", Kind::Admin).await;
    let anna = person(&bench, "anna", Kind::User).await;
    let kind = json!({"kind": "user", "reason": "x", "currentPassword": passphrase("two")});
    let account = format!("/v1/admin/accounts/{}", one.id);
    for (method, path, body) in [
        (Method::PUT, format!("{account}/kind"), kind),
        (Method::PUT, format!("{account}/suspension"), why("two")),
        (Method::DELETE, format!("{account}/suspension"), why("two")),
        (Method::DELETE, account.clone(), why("two")),
    ] {
        let answer = bench.call(method.clone(), &path, Some(&two.token), Some(body)).await;
        assert_eq!((answer.status.as_u16(), &*answer.code()), (403, "other_admin"), "{method}");
    }
    let rename = json!({"displayName": "Admin A"});
    bench.call(Method::PATCH, "/v1/me", Some(&two.token), Some(rename.clone())).await.expect(200);
    let path = format!("/v1/admin/accounts/{}/suspension", anna.id);
    bench.call(Method::PUT, &path, Some(&two.token), Some(why("two"))).await.expect(200);
    let rename = json!({"displayName": "Someone else"});
    bench.call(Method::PATCH, "/v1/me", Some(&two.token), Some(rename)).await.expect(200);
    let line = || async {
        bench.get_as(&one.token, "/v1/admin/log").await.expect(200)["items"][0].clone()
    };
    assert_eq!(line().await["adminName"], "Admin A");
    // He may leave, since another one remains; what he did keeps its name.
    let own = json!({"currentPassword": passphrase("two")});
    bench.call(Method::DELETE, "/v1/me", Some(&two.token), Some(own)).await.expect(204);
    let line = line().await;
    assert_eq!((&line["adminName"], &line["admin"]), (&json!("Admin A"), &json!(two.id)));
}

/// L5.
#[tokio::test]
async fn a_name_is_what_its_reader_sees() {
    let bench = Bench::new();
    for (field, value) in [
        ("displayName", "Jean\u{202e}einomel\u{202c}"),
        ("displayName", "\u{3164}\u{2800}\u{115f}\u{1160}"),
        ("email", "a\u{202e}b@example.org"),
    ] {
        let mut body = registration("eve");
        body[field] = json!(value);
        bench.post("/v1/auth/register", body).await.expect(400);
    }
    // Older accounts have some.
    let boss = person(&bench, "boss", Kind::Admin).await;
    let eve = person(&bench, "eve", Kind::User).await;
    bench.sql("UPDATE users SET display_name = 'A\u{202e}B' WHERE id = ?1", [&eve.id]);
    let path = format!("/v1/admin/accounts/{}", eve.id);
    let page = bench.get_as(&boss.token, &path).await.expect(200);
    assert_eq!(page["account"]["displayName"], "AB");
}

/// L7.
#[tokio::test]
async fn a_crowd_of_new_accounts_does_not_close_the_door() {
    let bench = strict();
    let fresh = bench.token("fresh").await;
    let own = bench.get_as(&fresh, ASK).await.expect(200);
    assert!(own["openFrom"].as_i64().unwrap() > bus_backend::core::clock::real_now());
    let answer = bench.call(Method::PUT, ASK, Some(&fresh), Some(request())).await;
    assert_eq!((answer.status.as_u16(), &*answer.code()), (403, "account_too_new"));
    // Older accounts, all behind one address.
    let mut accepted = Vec::new();
    for i in 0..9 {
        let one = person(&bench, &format!("crowd{i}"), Kind::User).await;
        let answer = from(&bench, "192.0.2.9", Method::PUT, ASK, &one.token, request()).await;
        if answer.status == 200 {
            accepted.push(one);
        }
    }
    assert_eq!(accepted.len(), 5);
    let boss = person(&bench, "boss", Kind::Admin).await;
    let list = waiting(&bench, &boss).await;
    let ids: Vec<_> =
        list["items"].as_array().unwrap().iter().map(|r| r["requestId"].clone()).collect();
    let body = json!({"requestIds": ids, "answer": "Demande sans suite"});
    let done = bench.post_as(&boss.token, "/v1/admin/refusals", body.clone()).await.expect(200);
    assert_eq!(done["refused"], 5);
    assert_eq!(waiting(&bench, &boss).await["waiting"], 0);
    let mine = bench.get_as(&accepted[0].token, ASK).await.expect(200);
    assert_eq!(mine["request"]["answer"], "Demande sans suite");
    let again = bench.post_as(&boss.token, "/v1/admin/refusals", body).await.expect(200);
    assert_eq!(again["refused"], 0);
}

/// L9. The command of the server, as the operator runs it.
#[tokio::test]
async fn the_command_only_takes_the_kind_of_an_admin_away() {
    let bench = Bench::new();
    person(&bench, "boss", Kind::Admin).await;
    let town = person(&bench, "town", Kind::Administration).await;
    let run = |options: &[&str]| {
        let done = Command::new(env!("CARGO_BIN_EXE_bus-backend"))
            .env("DATA_DIR", bench.dir.path())
            .args(["set-admin", &town.id])
            .args(options)
            .output()
            .unwrap();
        (done.status.success(), String::from_utf8(done.stdout).unwrap())
    };
    let (_, shown) = run(&["--revoke"]);
    assert!(shown.contains("administration"), "{shown}");
    assert!(!run(&["--revoke", "--confirm"]).0);
    assert_eq!(kind_of(&bench, &town).await, "administration");
    assert!(run(&["--confirm"]).0 && run(&["--revoke", "--confirm"]).0);
    assert_eq!(kind_of(&bench, &town).await, "user");
}

/// L11.
#[tokio::test]
async fn a_list_masks_the_addresses_and_opened_pages_are_counted() {
    let bench = Bench::new();
    let boss = person(&bench, "boss", Kind::Admin).await;
    let anna = person(&bench, "anna", Kind::User).await;
    ask(&bench, &anna).await;
    let path = "/v1/admin/accounts/search";
    let list = bench.post_as(&boss.token, path, json!({"query": "anna@"})).await.expect(200);
    assert_eq!(list["items"][0]["email"], "an***@example.org");
    assert_eq!(waiting(&bench, &boss).await["items"][0]["accountEmail"], "an***@example.org");
    for _ in 0..3 {
        let path = format!("/v1/admin/accounts/{}", anna.id);
        let page = bench.get_as(&boss.token, &path).await.expect(200);
        assert_eq!(page["account"]["email"], "anna@example.org");
    }
    let opened = || async {
        let log = bench.get_as(&boss.token, "/v1/admin/log").await.expect(200);
        let lines = log["items"].as_array().unwrap().clone();
        let is_opened = |line: &Value| line["action"].as_str().unwrap().starts_with("opened");
        lines.into_iter().filter(is_opened).collect::<Vec<_>>()
    };
    jobs::maintain(&bench.app).await.unwrap();
    assert!(opened().await.is_empty(), "the day is not over");
    bench.sql("UPDATE admin_reads SET day = day - 1", []);
    for _ in 0..2 {
        jobs::maintain(&bench.app).await.unwrap();
        let lines = opened().await;
        assert_eq!(lines.len(), 1, "one line a day");
        assert_eq!((&lines[0]["action"], &lines[0]["account"]), (&json!("opened:3"), &json!("")));
        assert_eq!(lines[0]["admin"], json!(boss.id));
    }
    assert!(
        !bench.get_as(&boss.token, "/v1/admin/log").await.expect(200).to_string().contains("anna@")
    );
}

/// Remarks: accented capitals, the copy of an admin, and the count of today.
#[tokio::test]
async fn small_things_of_the_review() {
    let bench = Bench::new();
    let boss = person(&bench, "boss", Kind::Admin).await;
    let zed = person(&bench, "zed", Kind::User).await;
    bench.sql("UPDATE users SET display_name = 'École Zed' WHERE id = ?1", [&zed.id]);
    for query in ["École", "école", "ÉCOLE Z"] {
        let body = json!({"query": query});
        let list = bench.post_as(&boss.token, "/v1/admin/accounts/search", body).await.expect(200);
        assert_eq!(list["items"].as_array().unwrap().len(), 1, "{query}");
    }
    let path = format!("/v1/admin/accounts/{}/suspension", zed.id);
    bench.call(Method::PUT, &path, Some(&boss.token), Some(why("boss"))).await.expect(200);
    let copy = bench.get_as(&boss.token, "/v1/me/export").await.expect(200);
    assert_eq!(copy["adminActions"][0]["action"], "suspended");
    assert!(!copy.to_string().contains(&zed.id), "nothing about somebody else");
    let statistics = bench.get_as(&boss.token, "/v1/admin/statistics").await.expect(200);
    let days = statistics["days"].as_array().unwrap();
    assert_eq!(days.last().unwrap()["activeAccounts"], Value::Null);
    bench.sql("UPDATE usage_days SET day = day - 1 WHERE name = 'active_accounts'", []);
    let statistics = bench.get_as(&boss.token, "/v1/admin/statistics").await.expect(200);
    assert_eq!(statistics["days"][0]["activeAccounts"], 2);
}
