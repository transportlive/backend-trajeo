//! Kinds of accounts: who opens what, what the admins do, and what they cannot do.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::{Method, header};
use bus_backend::core::clock::real_now;
use bus_backend::core::time::local_day;
use bus_backend::jobs;
use bus_backend::modules::accounts::model::{Act, Acted, Kind, OPERATOR};
use common::{Answer, Bench, passphrase, registration};
use serde_json::{Value, json};

const DAY: i64 = 86_400;

fn act() -> Act {
    Act { at: real_now(), admin: OPERATOR.into(), reason: String::new() }
}

struct Person {
    id: String,
    token: String,
    refresh: String,
}

/// An account of this kind, given as the server command does.
async fn person(bench: &Bench, name: &str, kind: Kind) -> Person {
    let session = bench.register(name).await;
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let id = text(&session["user"]["id"]);
    if kind != Kind::User {
        let wanted = id.clone();
        let done = bench.app.store(move |s| s.set_kind(&wanted, kind, &act())).await.unwrap();
        assert_eq!(done, Acted::Done);
    }
    Person { id, token: text(&session["accessToken"]), refresh: text(&session["refreshToken"]) }
}

fn departures() -> Value {
    json!({"name": "Vitrine", "content": {"type": "departures",
        "place": {"type": "stops", "stopIds": ["tec:B"]}}})
}

fn watch() -> Value {
    json!({"name": "Vigie", "content": {"type": "watch", "carriers": ["tec"],
        "widgets": ["vehicles", "delays"]}})
}

fn request() -> Value {
    json!({"organisation": "Ville", "position": "Mobilité", "email": "a@ville.example",
        "reason": "Informer les habitants"})
}

fn why(name: &str) -> Value {
    json!({"reason": "Un motif", "currentPassword": passphrase(name)})
}

/// Every new route against every kind: 1 opens, 0 is refused. `user, merchant,
/// administration, admin`.
#[tokio::test]
async fn each_kind_opens_its_routes_and_no_other() {
    let bench = Bench::populated();
    let kinds = [Kind::User, Kind::Merchant, Kind::Administration, Kind::Admin];
    let mut people = Vec::new();
    for (name, kind) in ["ada", "bob", "cleo", "boss"].into_iter().zip(kinds) {
        people.push(person(&bench, name, kind).await);
    }
    let (all, owners, admins) = ([1, 1, 1, 1], [0, 1, 1, 0], [0, 0, 0, 1]);
    let none = || None::<Value>;
    let kind = json!({"kind": "user", "reason": "x", "currentPassword": "x"});
    let answer = json!({"decision": "refused", "answer": "x"});
    let preview = json!({"content": departures()["content"]});
    let routes: Vec<(Method, &str, Option<Value>, [u8; 4])> = vec![
        (Method::GET, "/v1/me/administration-request", none(), all),
        (Method::DELETE, "/v1/me/administration-request", none(), all),
        (Method::GET, "/v1/me/boards", none(), all),
        (Method::GET, "/v1/me/boards/x", none(), all),
        (Method::DELETE, "/v1/me/boards/x", none(), all),
        (Method::DELETE, "/v1/me/boards/x/link", none(), all),
        (Method::POST, "/v1/me/boards", Some(departures()), owners),
        (Method::POST, "/v1/me/boards/preview", Some(preview), owners),
        (Method::PUT, "/v1/me/boards/x", Some(departures()), owners),
        (Method::POST, "/v1/me/boards/x/link", none(), owners),
        (Method::POST, "/v1/admin/accounts/search", Some(json!({})), admins),
        (Method::GET, "/v1/admin/accounts/x", none(), admins),
        (Method::DELETE, "/v1/admin/accounts/x", Some(why("boss")), admins),
        (Method::PUT, "/v1/admin/accounts/x/kind", Some(kind), admins),
        (Method::PUT, "/v1/admin/accounts/x/suspension", Some(why("boss")), admins),
        (Method::DELETE, "/v1/admin/accounts/x/suspension", none(), admins),
        (Method::GET, "/v1/admin/requests", none(), admins),
        (Method::POST, "/v1/admin/requests/x", Some(answer), admins),
        (Method::GET, "/v1/admin/statistics", none(), admins),
        (Method::GET, "/v1/admin/log", none(), admins),
    ];
    for (method, path, body, allowed) in routes {
        let anonymous = bench.call(method.clone(), path, None, body.clone()).await;
        assert_eq!(anonymous.status, 401, "{method} {path}");
        assert_eq!(anonymous.headers[header::CACHE_CONTROL], "no-store");
        for ((who, person), allowed) in kinds.iter().zip(&people).zip(allowed) {
            let answer = bench.call(method.clone(), path, Some(&person.token), body.clone()).await;
            let is_refused = answer.status == 403 && answer.code() == "forbidden";
            assert_eq!(!is_refused, allowed == 1, "{who:?} {method} {path}: {}", answer.status);
            assert_ne!(answer.status, 401, "{who:?} {method} {path}");
        }
    }
    // A merchant has the board of a shop, not the one of a network.
    let merchant = &people[1].token;
    bench.post_as(merchant, "/v1/me/boards", watch()).await.expect(403);
    let made = bench.post_as(merchant, "/v1/me/boards", departures()).await.expect(201);
    let path = format!("/v1/me/boards/{}", made["id"].as_str().unwrap());
    bench.call(Method::PUT, &path, Some(merchant), Some(watch())).await.expect(403);
    bench.post_as(&people[2].token, "/v1/me/boards", watch()).await.expect(201);
    // Being an admin is not being a moderator, and the other way round.
    bench.get_as(&people[3].token, "/v1/moderation/photos").await.expect(403);
    let id = people[0].id.clone();
    bench.app.store(move |s| s.set_moderator(&id, true)).await.unwrap();
    bench.get_as(&people[0].token, "/v1/admin/log").await.expect(403);
    let me = bench.get_as(&people[0].token, "/v1/me").await.expect(200);
    assert_eq!((&me["role"], &me["kind"]), (&json!("moderator"), &json!("user")));
}

#[tokio::test]
async fn nobody_gives_a_kind_to_himself() {
    let bench = Bench::new();
    for kind in ["administration", "admin", "moderator", ""] {
        let mut body = registration("eve");
        body["kind"] = json!(kind);
        bench.post("/v1/auth/register", body).await.expect(400);
    }
    // Words that the contract does not have change nothing.
    let mut body = registration("eve");
    for name in ["role", "moderator", "accountKind", "suspendedAt"] {
        body[name] = json!("admin");
    }
    let session = bench.post("/v1/auth/register", body).await.expect(201);
    assert_eq!(
        (&session["user"]["kind"], &session["user"]["role"]),
        (&json!("user"), &json!("user"))
    );
    let eve = session["accessToken"].as_str().unwrap();
    let patch = json!({"kind": "admin", "role": "moderator", "displayName": "Eve"});
    let user = bench.call(Method::PATCH, "/v1/me", Some(eve), Some(patch)).await.expect(200);
    assert_eq!(user["kind"], "user");
    let choose = |token: String, kind: &'static str| {
        let bench = &bench;
        async move {
            let body = Some(json!({"kind": kind}));
            bench.call(Method::PUT, "/v1/me/kind", Some(&token), body).await
        }
    };
    for kind in ["administration", "admin"] {
        choose(eve.into(), kind).await.expect(400);
    }
    assert_eq!(choose(eve.into(), "merchant").await.expect(200)["kind"], "merchant");
    // Boards would stay without anyone to see them.
    let made = bench.post_as(eve, "/v1/me/boards", departures()).await.expect(201);
    assert_eq!(choose(eve.into(), "user").await.code(), "boards_left");
    let path = format!("/v1/me/boards/{}", made["id"].as_str().unwrap());
    bench.call(Method::DELETE, &path, Some(eve), None).await.expect(204);
    assert_eq!(choose(eve.into(), "user").await.expect(200)["kind"], "user");
    for (name, kind) in [("town", Kind::Administration), ("boss", Kind::Admin)] {
        let person = person(&bench, name, kind).await;
        assert_eq!(choose(person.token, "merchant").await.code(), "forbidden");
    }
    let mut body = registration("shop");
    body["kind"] = json!("merchant");
    let session = bench.post("/v1/auth/register", body).await.expect(201);
    assert_eq!(session["user"]["kind"], "merchant");
}

#[tokio::test]
async fn an_administration_waits_for_an_admin() {
    let bench = Bench::populated();
    let town = person(&bench, "town", Kind::User).await;
    let boss = person(&bench, "boss", Kind::Admin).await;
    let path = "/v1/me/administration-request";
    let ask = |body: Value| bench.call(Method::PUT, path, Some(&town.token), Some(body));
    assert_eq!(bench.get_as(&town.token, path).await.expect(200)["request"], Value::Null);
    let mut bad = request();
    bad["email"] = json!("nobody");
    assert_eq!(ask(bad).await.code(), "invalid_field");
    assert_eq!(ask(request()).await.expect(200)["request"]["state"], "new");
    assert_eq!(ask(request()).await.code(), "request_waiting");
    // Asking gives nothing.
    assert_eq!(bench.get_as(&town.token, "/v1/me").await.expect(200)["kind"], "user");
    bench.post_as(&town.token, "/v1/me/boards", watch()).await.expect(403);

    let list = bench.get_as(&boss.token, "/v1/admin/requests?state=new").await.expect(200);
    assert_eq!((&list["waiting"], &list["items"][0]["organisation"]), (&json!(1), &json!("Ville")));
    let decide = |body: Value| {
        let path = format!("/v1/admin/requests/{}", town.id);
        let (bench, token) = (&bench, &boss.token);
        async move { bench.post_as(token, &path, body).await }
    };
    decide(json!({"decision": "new"})).await.expect(400);
    assert_eq!(decide(json!({"decision": "refused"})).await.code(), "invalid_field");
    decide(json!({"decision": "refused", "answer": "Adresse inconnue"})).await.expect(204);
    decide(json!({"decision": "accepted"})).await.expect(404);
    let mine = bench.get_as(&town.token, path).await.expect(200);
    assert_eq!(mine["request"]["answer"], "Adresse inconnue");
    bench.post_as(&town.token, "/v1/me/boards", watch()).await.expect(403);

    ask(request()).await.expect(200);
    bench.call(Method::DELETE, path, Some(&town.token), None).await.expect(204);
    ask(request()).await.expect(200);
    decide(json!({"decision": "accepted"})).await.expect(204);
    bench.post_as(&town.token, "/v1/me/boards", watch()).await.expect(201);
    assert_eq!(ask(request()).await.code(), "request_waiting", "nothing left to ask");
    let log = bench.get_as(&boss.token, "/v1/admin/log").await.expect(200);
    assert_eq!(log["items"][0]["action"], "request:accepted");
    assert_eq!(
        (&log["items"][0]["admin"], &log["items"][0]["account"]),
        (&json!(boss.id), &json!(town.id))
    );
}

async fn api_token(bench: &Bench, person: &Person, name: &str) -> String {
    let body = json!({"name": "script", "days": 30, "currentPassword": passphrase(name)});
    let made = bench.post_as(&person.token, "/v1/me/api-tokens", body).await.expect(201);
    made["token"].as_str().unwrap().to_owned()
}

async fn board_link(bench: &Bench, person: &Person, board: Value) -> (String, String) {
    let made = bench.post_as(&person.token, "/v1/me/boards", board).await.expect(201);
    let id = made["id"].as_str().unwrap().to_owned();
    let path = format!("/v1/me/boards/{id}/link");
    let link = bench.call(Method::POST, &path, Some(&person.token), None).await.expect(201);
    (id, link["secret"].as_str().unwrap().to_owned())
}

#[tokio::test]
async fn a_suspension_ends_everything_at_once() {
    let bench = Bench::populated();
    let boss = person(&bench, "boss", Kind::Admin).await;
    let shop = person(&bench, "shop", Kind::Merchant).await;
    let program = api_token(&bench, &shop, "shop").await;
    let (_, screen) = board_link(&bench, &shop, departures()).await;
    let phone = json!({"pushToken": "ExponentPushToken[abcdefghijklmnop]", "platform": "ios"});
    bench.post_as(&shop.token, "/v1/me/devices", phone).await.expect(204);
    bench.get_as(&program, "/v1/config").await.expect(200);
    bench.get_as(&screen, "/v1/display").await.expect(200);

    let path = format!("/v1/admin/accounts/{}/suspension", shop.id);
    let suspend = |body: Value| bench.call(Method::PUT, &path, Some(&boss.token), Some(body));
    // A stolen session of the admin is not enough.
    let wrong = json!({"reason": "x", "currentPassword": passphrase("wrong")});
    assert_eq!(suspend(wrong).await.code(), "invalid_credentials");
    assert_eq!(suspend(json!({"reason": "x"})).await.code(), "invalid_credentials");
    let empty = json!({"reason": " ", "currentPassword": passphrase("boss")});
    assert_eq!(suspend(empty).await.code(), "invalid_field");
    bench.get_as(&shop.token, "/v1/me").await.expect(200);
    assert!(suspend(why("boss")).await.expect(200)["account"]["suspendedAt"].is_i64());

    bench.get_as(&shop.token, "/v1/me").await.expect(401);
    bench.get_as(&program, "/v1/config").await.expect(401);
    assert_eq!(bench.get_as(&screen, "/v1/display").await.code(), "link_ended");
    let refresh = json!({"refreshToken": shop.refresh});
    bench.post("/v1/auth/refresh", refresh).await.expect(401);
    let id = shop.id.clone();
    assert!(bench.app.store(move |s| s.devices(&id)).await.unwrap().is_empty());
    let login = |name: &str| {
        let body = json!({"email": "shop@example.org", "password": passphrase(name)});
        let bench = &bench;
        async move { bench.post("/v1/auth/login", body).await }
    };
    assert_eq!(login("shop").await.code(), "suspended");
    assert_eq!(login("wrong").await.code(), "invalid_credentials", "a guess learns nothing");

    bench.call(Method::DELETE, &path, Some(&boss.token), None).await.expect(200);
    login("shop").await.expect(200);
    bench.get_as(&screen, "/v1/display").await.expect(200);
    bench.get_as(&program, "/v1/config").await.expect(401);
    let me = bench.get_as(&boss.token, &format!("/v1/admin/accounts/{}", shop.id)).await;
    let log = me.expect(200)["log"].clone();
    let actions: Vec<_> = log.as_array().unwrap().iter().map(|e| e["action"].clone()).collect();
    assert_eq!(actions, ["reactivated", "suspended", "kind:merchant"]);
}

#[tokio::test]
async fn the_last_admin_stays() {
    let bench = Bench::new();
    let boss = person(&bench, "boss", Kind::Admin).await;
    let account = format!("/v1/admin/accounts/{}", boss.id);
    let kind = json!({"kind": "user", "reason": "x", "currentPassword": passphrase("boss")});
    let (as_kind, as_suspended) = (format!("{account}/kind"), format!("{account}/suspension"));
    let own = json!({"currentPassword": passphrase("boss")});
    for (method, path, body) in [
        (Method::PUT, &*as_kind, kind.clone()),
        (Method::PUT, &*as_suspended, why("boss")),
        (Method::DELETE, &*account, why("boss")),
        (Method::DELETE, "/v1/me", own),
    ] {
        let answer = bench.call(method.clone(), path, Some(&boss.token), Some(body)).await;
        assert_eq!(
            (answer.status.as_u16(), &*answer.code()),
            (409, "last_admin"),
            "{method} {path}"
        );
    }
    let id = boss.id.clone();
    let revoked = bench.app.store(move |s| s.set_kind(&id, Kind::User, &act())).await.unwrap();
    assert_eq!(revoked, Acted::LastAdmin, "nor by the command");
    // A suspended admin does not count, and an app cannot make one.
    let other = person(&bench, "other", Kind::Admin).await;
    let theirs = format!("/v1/admin/accounts/{}", other.id);
    let path = format!("{theirs}/suspension");
    bench.call(Method::PUT, &path, Some(&boss.token), Some(why("boss"))).await.expect(200);
    let answer = bench.call(Method::DELETE, &account, Some(&boss.token), Some(why("boss"))).await;
    assert_eq!(answer.code(), "last_admin");
    let admin = json!({"kind": "admin", "reason": "x", "currentPassword": passphrase("boss")});
    let their_kind = format!("{theirs}/kind");
    bench.call(Method::PUT, &their_kind, Some(&boss.token), Some(admin)).await.expect(400);
    bench.call(Method::DELETE, &path, Some(&boss.token), None).await.expect(200);
    bench.call(Method::PUT, &as_kind, Some(&boss.token), Some(kind)).await.expect(200);
    bench.get_as(&boss.token, "/v1/admin/log").await.expect(403);
}

/// Two admins who remove each other at the same time: one of them stays.
#[tokio::test]
async fn two_admins_cannot_both_leave() {
    let bench = Bench::new();
    let one = person(&bench, "one", Kind::Admin).await.id;
    let two = person(&bench, "two", Kind::Admin).await.id;
    let leave = |id: String| bench.app.store(move |s| s.set_kind(&id, Kind::User, &act()));
    let (first, second) = tokio::join!(leave(one), leave(two));
    let mut outcomes = [first.unwrap(), second.unwrap()].map(|o| format!("{o:?}"));
    outcomes.sort();
    assert_eq!(outcomes, ["Done", "LastAdmin"]);
}

#[tokio::test]
async fn an_admin_sees_accounts_and_totals_only() {
    let bench = Bench::populated();
    let boss = person(&bench, "boss", Kind::Admin).await;
    let anna = person(&bench, "anna", Kind::User).await;
    let token = api_token(&bench, &anna, "anna").await;
    let put = |path: &'static str, body: Value| {
        bench.call(Method::PUT, path, Some(&anna.token), Some(body))
    };
    put("/v1/me/favorites/route/tec:R2", json!({})).await.expect(200);
    let zone = json!({"name": "Maison", "center": {"lat": 50.0, "lon": 4.0}, "radiusMeters": 200});
    bench.post_as(&anna.token, "/v1/me/zones", zone).await.expect(201);
    let mut seen = String::new();
    let mut keep = |answer: Answer| {
        let value = answer.expect(200);
        seen += &value.to_string();
        value
    };
    let search = |body: Value| bench.post_as(&boss.token, "/v1/admin/accounts/search", body);
    let found = keep(search(json!({"query": "ANNA@"})).await);
    let account = found["items"][0].as_object().unwrap();
    let mut fields: Vec<_> = account.keys().map(String::as_str).collect();
    fields.sort_unstable();
    let expected =
        ["boards", "createdAt", "displayName", "email", "id", "kind", "moderator", "suspendedAt"];
    assert_eq!(fields, expected);
    keep(bench.get_as(&boss.token, &format!("/v1/admin/accounts/{}", anna.id)).await);
    let statistics = keep(bench.get_as(&boss.token, "/v1/admin/statistics").await);
    assert_eq!(statistics["accounts"]["byKind"]["admin"], 1);
    assert_eq!(
        (&statistics["accounts"]["total"], &statistics["apiTokens"]),
        (&json!(2), &json!(1))
    );
    let today = &statistics["days"][0];
    assert_eq!((&today["newAccounts"], &today["activeAccounts"]), (&json!(2), &json!(2)));
    let hash =
        bench.app.store(|s| s.user_by_email("anna@example.org")).await.unwrap().unwrap().password;
    for secret in ["tec:R2", "Maison", "argon2", &hash, &token, &token[..10], &anna.token] {
        assert!(!seen.contains(secret), "{secret}");
    }
    let statistics = statistics.to_string();
    for personal in ["anna", &anna.id, "example.org"] {
        assert!(!statistics.contains(personal), "{personal}");
    }
    // What is typed is not a pattern, and an id finds its account.
    for (query, count) in [("%", 0), ("_", 0), (anna.id.as_str(), 1), ("", 2)] {
        let found = search(json!({"query": query})).await.expect(200);
        assert_eq!(found["items"].as_array().unwrap().len(), count, "{query}");
    }
    let admins = search(json!({"kind": "admin", "suspended": false})).await.expect(200);
    assert_eq!(admins["items"].as_array().unwrap().len(), 1);
    search(json!({"kind": "boss"})).await.expect(400);
    bench.get_as(&boss.token, "/v1/admin/statistics?days=91").await.expect(400);
}

#[tokio::test]
async fn the_log_is_not_rewritten() {
    let bench = Bench::new();
    let boss = person(&bench, "boss", Kind::Admin).await;
    let anna = person(&bench, "anna", Kind::User).await;
    let path = format!("/v1/admin/accounts/{}", anna.id);
    bench.call(Method::DELETE, &path, Some(&boss.token), Some(why("boss"))).await.expect(204);
    bench.call(Method::DELETE, &path, Some(&boss.token), Some(why("boss"))).await.expect(404);
    bench.get_as(&anna.token, "/v1/me").await.expect(401);
    for method in [Method::DELETE, Method::PUT, Method::POST, Method::PATCH] {
        bench.call(method, "/v1/admin/log", Some(&boss.token), Some(json!({}))).await.expect(405);
    }
    let log = bench.get_as(&boss.token, "/v1/admin/log").await.expect(200);
    assert_eq!(
        (&log["items"][0]["action"], &log["items"][0]["reason"]),
        (&json!("deleted"), &json!("Un motif"))
    );
    assert!(!log.to_string().contains("anna"), "the id only");
    // Even with the database in hand, the program cannot; after a year they leave.
    let open = || rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
    let db = open();
    assert!(db.execute("UPDATE admin_log SET reason = 'x'", []).is_err());
    assert!(db.execute("DELETE FROM admin_log", []).is_err());
    db.execute(
        "INSERT INTO admin_log (at, admin, account, action, reason) VALUES (?1, 'a', 'b', 'old', '')",
        [real_now() - 366 * DAY],
    )
    .unwrap();
    db.execute("INSERT INTO usage_days VALUES (?1, 'requests', 5)", [local_day(real_now()) - 800])
        .unwrap();
    drop(db);
    jobs::maintain(&bench.app).await.unwrap();
    let count = |sql: &str| open().query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT COUNT(*) FROM admin_log WHERE action = 'old'"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM admin_log"), 2);
    assert_eq!(count("SELECT COUNT(*) FROM usage_days WHERE value = 5"), 0);
    assert!(count("SELECT value FROM usage_days WHERE name = 'requests'") >= 8);
}

#[tokio::test]
async fn everything_new_is_in_the_copy_and_leaves_with_the_account() {
    let bench = Bench::populated();
    person(&bench, "boss", Kind::Admin).await;
    let town = person(&bench, "town", Kind::User).await;
    let path = "/v1/me/administration-request";
    bench.call(Method::PUT, path, Some(&town.token), Some(request())).await.expect(200);
    let (id, reason) = (town.id.clone(), Act { reason: "Bienvenue".into(), ..act() });
    let state = bus_backend::modules::organisations::model::State::Accepted;
    let done = bench.app.store(move |s| s.decide_administration_request(&id, state, &reason));
    assert!(done.await.unwrap());
    let (_, secret) = board_link(&bench, &town, watch()).await;
    let copy = bench.get_as(&town.token, "/v1/me/export").await.expect(200);
    assert_eq!(copy["user"]["kind"], "administration");
    assert_eq!(copy["boards"][0]["name"], "Vigie");
    assert_eq!(copy["administrationRequest"]["answer"], "Bienvenue");
    assert_eq!(copy["accountDecisions"][0]["action"], "request:accepted");
    assert!(copy["accountDecisions"][0].get("admin").is_none());
    assert!(!copy.to_string().contains(&secret));
    let body = Some(json!({"currentPassword": passphrase("town")}));
    bench.call(Method::DELETE, "/v1/me", Some(&town.token), body).await.expect(204);
    let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
    for table in ["boards", "administration_requests"] {
        let left: i64 =
            db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "{table}");
    }
    bench.get_as(&secret, "/v1/display").await.expect(401);
}

#[tokio::test]
async fn requests_and_accounts_expire() {
    let bench =
        Bench::with(&[("INACTIVE_ACCOUNT_DAYS", "100")], bus_backend::core::clock::Clock::Real);
    let boss = person(&bench, "boss", Kind::Admin).await;
    let mut ids = Vec::new();
    for name in ["old", "recent", "town"] {
        let one = person(&bench, name, Kind::User).await;
        let path = "/v1/me/administration-request";
        bench.call(Method::PUT, path, Some(&one.token), Some(request())).await.expect(200);
        ids.push(one.id);
    }
    let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
    let ago = |days: i64| real_now() - days * DAY;
    let set = "UPDATE administration_requests SET created_at = ?1, decided_at = ?1, state = ?2 WHERE user_id = ?3";
    db.execute(set, rusqlite::params![ago(181), "refused", ids[0]]).unwrap();
    db.execute(set, rusqlite::params![ago(179), "refused", ids[1]]).unwrap();
    db.execute(set, rusqlite::params![ago(900), "accepted", ids[2]]).unwrap();
    db.execute("UPDATE users SET kind = 'administration' WHERE id = ?1", [&ids[2]]).unwrap();
    // Nobody signed in for long: the last admin stays all the same.
    db.execute("UPDATE users SET last_active_day = 0 WHERE id = ?1", [&boss.id]).unwrap();
    jobs::maintain(&bench.app).await.unwrap();
    let left: i64 =
        db.query_row("SELECT COUNT(*) FROM administration_requests", [], |r| r.get(0)).unwrap();
    assert_eq!(left, 2);
    let is_there = bench.app.store(move |s| s.user(&boss.id)).await.unwrap();
    assert!(is_there.is_some());
}
