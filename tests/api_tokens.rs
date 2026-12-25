//! Tokens for the public data: what they open, what they never open, how much.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use axum::body::Body;
use axum::http::{Method, Request, header};
use bus_backend::core::clock::real_now;
use bus_backend::core::database::Database;
use bus_backend::jobs;
use bus_backend::modules::api_tokens::service::settle;
use common::{Answer, Bench, passphrase};
use serde_json::{Value, json};

async fn create(bench: &Bench, session: &str, name: &str, days: u32) -> Answer {
    let body = json!({"name": name, "days": days, "currentPassword": passphrase("ada")});
    bench.post_as(session, "/v1/me/api-tokens", body).await
}

/// An account, its session and one API token.
async fn holder(bench: &Bench) -> (String, String) {
    let session = bench.token("ada").await;
    let created = create(bench, &session, "script", 30).await.expect(201);
    (session, created["token"].as_str().unwrap().to_owned())
}

/// Requests that the tests of the limits must not slow down.
const WIDE: [(&str, &str); 3] = [
    ("API_UNITS_PER_MINUTE", "100000"),
    ("API_UNITS_PER_DAY", "1000000"),
    ("API_GLOBAL_UNITS_PER_MINUTE", "1000000"),
];

fn header(answer: &Answer, name: &str) -> i64 {
    answer.headers[name].to_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn a_token_is_created_listed_used_and_revoked() {
    let bench = Bench::populated();
    let session = bench.token("ada").await;
    let answer = create(&bench, &session, "  my script ", 90).await;
    assert_eq!(answer.headers[header::CACHE_CONTROL], "no-store");
    let created = answer.expect(201);
    let token = created["token"].as_str().unwrap();
    assert!(token.starts_with("trj_") && token.len() == 47);
    let life = created["expiresAt"].as_i64().unwrap() - created["createdAt"].as_i64().unwrap();
    assert_eq!((life, &created["name"]), (90 * 86_400, &json!("my script")));

    let list = bench.get_as(&session, "/v1/me/api-tokens").await.expect(200);
    assert_eq!(list["items"][0]["prefix"], token[..10]);
    assert_eq!(list["items"][0]["lastUsedDate"], Value::Null);
    assert!(!list.to_string().contains(token), "shown once");
    assert_eq!((&list["usage"]["today"], &list["usage"]["perDay"]), (&json!(0), &json!(5_000)));

    let answer = bench.get_as(token, "/v1/vehicles").await;
    assert_eq!((header(&answer, "x-ratelimit-limit"), answer.status.as_u16()), (60, 200));
    assert_eq!(header(&answer, "x-ratelimit-remaining"), 55);
    assert_eq!(header(&answer, "x-ratelimit-day-remaining"), 4_995);
    assert_eq!(answer.headers["x-data-license"], "CC BY 4.0");
    let credit = answer.headers["x-data-attribution"].to_str().unwrap();
    assert!(credit.starts_with("Source: LETEC - Open Data - 2026-12-22"), "{credit}");

    let list = bench.get_as(&session, "/v1/me/api-tokens").await.expect(200);
    assert_eq!(list["usage"]["today"], 5);
    assert!(list["items"][0]["lastUsedDate"].is_string());

    let path = format!("/v1/me/api-tokens/{}", list["items"][0]["id"].as_str().unwrap());
    let other = bench.token("bob").await;
    let answer = bench.call(Method::DELETE, &path, Some(&other), None).await;
    assert_eq!(answer.code(), "not_found", "of someone else");
    assert_eq!(bench.call(Method::DELETE, &path, Some(&session), None).await.status, 204);
    let answer = bench.get_as(token, "/v1/vehicles").await;
    assert_eq!((answer.status.as_u16(), answer.code().as_str()), (401, "unauthorized"));
    assert_eq!(answer.headers[header::WWW_AUTHENTICATE], "Bearer");
}

#[tokio::test]
async fn creating_needs_the_password_and_has_bounds() {
    let bench = Bench::populated();
    let session = bench.token("ada").await;
    for body in [
        json!({"name": "a", "days": 30}),
        json!({"name": "a", "days": 30, "currentPassword": "not this one"}),
    ] {
        let answer = bench.post_as(&session, "/v1/me/api-tokens", body).await;
        assert_eq!((answer.status.as_u16(), answer.code().as_str()), (403, "invalid_credentials"));
    }
    for (name, days) in [("", 30), ("a", 31), ("a", 0), ("a\u{7}", 30), (&"x".repeat(61), 30)] {
        assert_eq!(create(&bench, &session, name, days).await.code(), "bad_request", "{name}");
    }
    let mut waiting = Vec::new();
    for _ in 0..8 {
        waiting.push(create(&bench, &session, "same", 365));
    }
    let answers = futures_util::future::join_all(waiting).await;
    let created = answers.iter().filter(|a| a.status == 201).count();
    let refused = answers.iter().filter(|a| a.code() == "conflict").count();
    assert_eq!((created, refused), (5, 3));
    let off = Bench::populated_with(&[("API_UNITS_PER_DAY", "0")]);
    let session = off.token("ada").await;
    assert_eq!(create(&off, &session, "a", 30).await.code(), "feature_disabled");
    assert_eq!(off.get("/v1/developers").await.expect(200)["enabled"], false);
}

/// What a token may open, written here again on purpose.
const OPEN: [(&str, &str); 35] = [
    ("get", "/v1/alerts"),
    ("get", "/v1/alerts/{id}"),
    ("get", "/v1/carriers"),
    ("get", "/v1/carriers/{id}"),
    ("get", "/v1/carriers/{id}/tickets"),
    ("get", "/v1/config"),
    ("get", "/v1/detours"),
    ("get", "/v1/detours/{id}"),
    ("get", "/v1/developers"),
    ("get", "/v1/disruptions"),
    ("get", "/v1/history/range"),
    ("get", "/v1/names"),
    ("get", "/v1/open/datasets"),
    ("get", "/v1/open/datasets/{file}"),
    ("get", "/v1/open/stats"),
    ("get", "/v1/openapi.json"),
    ("get", "/v1/routes"),
    ("get", "/v1/routes/{id}"),
    ("get", "/v1/search"),
    ("get", "/v1/statistics/lines"),
    ("get", "/v1/statistics/lines/{id}"),
    ("get", "/v1/statistics/network"),
    ("get", "/v1/statistics/range"),
    ("get", "/v1/shapes"),
    ("get", "/v1/stops"),
    ("get", "/v1/stops/{id}"),
    ("get", "/v1/stops/{id}/departures"),
    ("get", "/v1/traffic"),
    ("get", "/v1/vehicles"),
    ("get", "/v1/vehicles/{handle}"),
    ("post", "/v1/geocode"),
    ("post", "/v1/geocode/reverse"),
    ("post", "/v1/history/zone"),
    ("post", "/v1/mcp"),
    ("post", "/v1/plan"),
];

/// Every operation of the document, with a real path.
fn operations(document: &Value) -> Vec<(String, String, String)> {
    let mut all = Vec::new();
    for (path, methods) in document["paths"].as_object().unwrap() {
        let real = path
            .replace("{kind}", "route")
            .replace("{file}", "320.webp")
            .replace("{id}", "tec:R1")
            .replace("{handle}", "1");
        for method in methods.as_object().unwrap().keys() {
            all.push((method.clone(), path.clone(), real.clone()));
        }
    }
    all
}

#[tokio::test]
async fn a_data_token_opens_nothing_else_on_any_route() {
    let bench = Bench::populated_with(&WIDE);
    let (_, token) = holder(&bench).await;
    let document = bench.get("/v1/openapi.json").await.expect(200);
    let mut opened = BTreeSet::new();
    for (method, path, real) in operations(&document) {
        // Probes are outside everything: they read no header.
        if !path.starts_with("/v1/") {
            continue;
        }
        let verb: Method = method.to_uppercase().parse().unwrap();
        let body = (verb != Method::GET).then(|| json!({}));
        let answer = bench.call(verb, &real, Some(&token), body).await;
        assert_ne!(answer.status, 401, "{method} {path}");
        if answer.status == 403 {
            assert_eq!(answer.code(), "forbidden", "{method} {path}");
        } else {
            opened.insert((method, path));
        }
    }
    let expected: BTreeSet<(String, String)> =
        OPEN.iter().map(|(m, p)| ((*m).to_owned(), (*p).to_owned())).collect();
    assert_eq!(opened, expected);
    // Other verbs on open paths, and paths that do not exist.
    for verb in [Method::PUT, Method::PATCH, Method::DELETE, Method::POST] {
        assert_eq!(bench.call(verb, "/v1/vehicles", Some(&token), None).await.status, 403);
    }
    assert_eq!(bench.get_as(&token, "/v1/nothing").await.status, 404);
    assert_eq!(bench.call(Method::HEAD, "/v1/config", Some(&token), None).await.status, 200);
}

/// The document holds every route of the code: without this, the test above
/// could miss one.
#[tokio::test]
async fn every_route_of_the_code_is_documented() {
    let document = Bench::new().get("/v1/openapi.json").await.expect(200);
    let documented: BTreeSet<String> =
        document["paths"].as_object().unwrap().keys().cloned().collect();
    let mut found = BTreeSet::from(["/v1/mcp".to_owned()]);
    let modules = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/modules");
    let folders = |of: &Path| fs::read_dir(of).unwrap().map(|e| e.unwrap().path());
    let nested = |of: std::path::PathBuf| {
        let inside: Vec<_> = folders(&of).filter(|path| path.is_dir()).collect();
        [of].into_iter().chain(inside)
    };
    for folder in folders(&modules).filter(|path| path.is_dir()).flat_map(nested) {
        let file = folder.join("controller.rs");
        let Ok(text) = fs::read_to_string(file) else { continue };
        for part in text.split(".route(").skip(1) {
            if let Some(path) = part.trim_start().strip_prefix('"') {
                found.insert(path.split('"').next().unwrap().to_owned());
            }
        }
    }
    // HTML for search engines, read by the web server of the site.
    found.retain(|path| !path.starts_with("/pages/") && path != "/robots.txt");
    assert_eq!(found, documented);
}

#[tokio::test]
async fn sessions_and_data_tokens_are_never_taken_for_one_another() {
    let bench = Bench::populated();
    let (session, token) = holder(&bench).await;
    let answer = bench.post_as(&session, "/v1/mcp", json!({})).await;
    assert_eq!(answer.status, 401, "a session does not open the MCP server");
    assert_eq!(bench.get_as(&token, "/v1/me").await.status, 403);
    let both = |first: &str, second: &str| {
        Request::get("/v1/me")
            .header(header::AUTHORIZATION, format!("Bearer {first}"))
            .header(header::AUTHORIZATION, format!("Bearer {second}"))
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(bench.send(both(&session, &token)).await.status, 401);
    assert_eq!(bench.send(both(&token, &session)).await.status, 401);
    for wrong in [format!("Basic {token}"), token.clone(), format!("Bearer {session}, {token}")] {
        let request = Request::get("/v1/me").header(header::AUTHORIZATION, &wrong);
        let answer = bench.send(request.body(Body::empty()).unwrap()).await;
        assert_eq!(answer.status, 401);
    }
    // Neither in the address.
    let path = format!("/v1/me?access_token={token}&token={token}");
    assert_eq!(bench.get(&path).await.status, 401);
}

#[tokio::test]
async fn a_new_password_and_a_deletion_end_the_tokens() {
    let bench = Bench::populated();
    let (session, token) = holder(&bench).await;
    let copy = bench.get_as(&session, "/v1/me/export").await.expect(200);
    assert_eq!(copy["apiAccess"]["tokens"][0]["name"], "script");
    assert!(!copy.to_string().contains(&token), "the copy holds no secret");
    let change = json!({"currentPassword": passphrase("ada"), "newPassword": passphrase("eve")});
    let answer = bench.call(Method::PATCH, "/v1/me", Some(&session), Some(change)).await;
    assert_eq!(answer.status, 200);
    assert_eq!(bench.get_as(&token, "/v1/config").await.status, 401);

    let bench = Bench::populated();
    let (session, token) = holder(&bench).await;
    let used = bench.get_as(&token, "/v1/config").await;
    assert_eq!(used.status, 200);
    let password = json!({"currentPassword": passphrase("ada")});
    let answer = bench.call(Method::DELETE, "/v1/me", Some(&session), Some(password)).await;
    assert_eq!(answer.status, 204);
    assert_eq!(bench.get_as(&token, "/v1/config").await.status, 401);
    // The counters still in memory write nothing for it.
    let app = bench.app.clone();
    bench.app.store(move |s| settle(&app, s, true)).await.unwrap();
    assert_eq!(rows(&bench, "SELECT COUNT(*) FROM api_usage"), 0);
    assert_eq!(rows(&bench, "SELECT COUNT(*) FROM api_tokens"), 0);
}

fn rows(bench: &Bench, sql: &str) -> i64 {
    let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn change(bench: &Bench, sql: &str, value: i64) {
    let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
    db.execute(sql, [value]).unwrap();
}

#[tokio::test]
async fn an_expired_token_opens_nothing_and_says_so_for_a_while() {
    let bench = Bench::populated();
    let (session, token) = holder(&bench).await;
    change(&bench, "UPDATE api_tokens SET expires_at = ?1", real_now() - 1);
    assert_eq!(bench.get_as(&token, "/v1/config").await.status, 401);
    let list = bench.get_as(&session, "/v1/me/api-tokens").await.expect(200);
    assert_eq!(list["items"][0]["expired"], true);
    // It does not take the place of a token that works.
    for _ in 0..5 {
        create(&bench, &session, "new", 30).await.expect(201);
    }
    change(&bench, "UPDATE api_tokens SET expires_at = ?1 WHERE name = 'script'", 1);
    jobs::maintain(&bench.app).await.unwrap();
    assert_eq!(rows(&bench, "SELECT COUNT(*) FROM api_tokens"), 5);
}

#[tokio::test]
async fn the_allowance_belongs_to_the_account_and_holds_in_parallel() {
    let bench = Bench::populated();
    let (session, first) = holder(&bench).await;
    let second = create(&bench, &session, "other", 30).await.expect(201);
    let second = second["token"].as_str().unwrap();
    let calls = (0..200).map(|i| {
        let token = if i % 2 == 0 { first.as_str() } else { second };
        bench.get_as(token, "/v1/config")
    });
    let answers = futures_util::future::join_all(calls).await;
    let served = answers.iter().filter(|a| a.status == 200).count();
    // One more unit comes back each second that the test lasts.
    assert!((60..=70).contains(&served), "{served}");
    let refused = answers.iter().find(|a| a.status == 429).unwrap();
    assert_eq!(refused.code(), "rate_limited");
    assert!((1..=60).contains(&header(refused, "retry-after")));
    let answer = bench.get_as(second, "/v1/config").await;
    assert_eq!(answer.status, 429, "all the tokens together");
    // Riders, and the owner in the app, are not concerned.
    assert_eq!(bench.get("/v1/config").await.status, 200);
    assert_eq!(bench.get_as(&session, "/v1/me").await.status, 200);
}

#[tokio::test]
async fn the_count_of_the_day_survives_a_restart() {
    let settings = [WIDE[0], ("API_UNITS_PER_DAY", "150"), WIDE[2]];
    let bench = Bench::populated_with(&settings);
    let (session, token) = holder(&bench).await;
    for _ in 0..30 {
        assert_eq!(bench.get_as(&token, "/v1/config").await.status, 200);
    }
    // Written once, ahead of what was used.
    assert_eq!(rows(&bench, "SELECT used FROM api_usage"), 101);
    let again = |dir: &Path| Database::open(&dir.join("bus.db")).unwrap();
    // A crash: the reserve counts as used, never less than the truth.
    let known = again(bench.dir.path()).api_usage(&user_of(&bench)).unwrap().unwrap();
    assert!(known.used >= 30);
    // A clean stop: the exact count.
    let app = bench.app.clone();
    bench.app.store(move |s| settle(&app, s, true)).await.unwrap();
    assert_eq!(rows(&bench, "SELECT used FROM api_usage"), 30);
    let list = bench.get_as(&session, "/v1/me/api-tokens").await.expect(200);
    assert_eq!(list["usage"]["today"], 30);
    // The memory is empty now, as after a start.
    for _ in 0..120 {
        assert_eq!(bench.get_as(&token, "/v1/config").await.status, 200);
    }
    let last = bench.get_as(&token, "/v1/config").await;
    assert_eq!((last.status.as_u16(), header(&last, "x-ratelimit-day-remaining")), (429, 0));
    assert!(header(&last, "retry-after") <= 90_000);
}

fn user_of(bench: &Bench) -> String {
    let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
    db.query_row("SELECT id FROM users", [], |r| r.get(0)).unwrap()
}

#[tokio::test]
async fn all_the_accounts_together_have_a_ceiling() {
    let bench = Bench::populated_with(&[("API_GLOBAL_UNITS_PER_MINUTE", "20")]);
    let (_, token) = holder(&bench).await;
    let calls = (0..40).map(|_| bench.get_as(&token, "/v1/config"));
    let answers = futures_util::future::join_all(calls).await;
    let busy = answers.iter().find(|a| a.status == 503).unwrap();
    assert_eq!(busy.code(), "unavailable");
    assert!(busy.headers.contains_key(header::RETRY_AFTER));
    assert_eq!(bench.get("/v1/config").await.status, 200, "riders are served");
}

/// Guessing costs the allowance of the address, and finds nothing: 256 bits.
#[tokio::test]
async fn guesses_are_refused_and_slowed_down() {
    let bench = Bench::populated_with(&[("RATE_FACTOR", "1")]);
    let mut statuses = Vec::new();
    for i in 0..200 {
        let guess = format!("trj_{i:043}");
        statuses.push(bench.get_as(&guess, "/v1/config").await.status.as_u16());
    }
    assert!(statuses[..100].iter().all(|s| *s == 401));
    assert_eq!(statuses[199], 429);
    for odd in ["trj_", "trj_short", &format!("trj_{}", "é".repeat(22)), &"trj_x".repeat(900)] {
        let bench = Bench::populated();
        let request = Request::get("/v1/config")
            .header(header::AUTHORIZATION, format!("Bearer {odd}").as_bytes());
        assert_eq!(bench.send(request.body(Body::empty()).unwrap()).await.status, 401);
    }
}

/// What a crashed disk or a stolen copy would tell.
#[tokio::test]
async fn the_token_is_written_nowhere() {
    let bench = Bench::populated();
    let (_, token) = holder(&bench).await;
    bench.get_as(&token, "/v1/vehicles").await.expect(200);
    let secret = &token.as_bytes()[10..];
    let mut files = vec![bench.dir.path().to_owned()];
    let mut read = 0;
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        assert!(!bytes.windows(secret.len()).any(|w| w == secret), "{}", path.display());
        read += 1;
    }
    assert!(read >= 2);
}
