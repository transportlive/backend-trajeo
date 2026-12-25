//! Televisions connected with a short code.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::body::Body;
use axum::http::{Method, Request, header};
use bus_backend::core::clock::real_now;
use bus_backend::core::time::local_day;
use bus_backend::jobs;
use bus_backend::modules::accounts::model::{Act, Kind};
use common::people::{Person, person};
use common::{Answer, Bench};
use serde_json::{Value, json};

const TV: &str = "/v1/televisions";
const CHECK: &str = "/v1/me/televisions/code";

/// With the limits of a real server, behind its proxy.
fn strict() -> Bench {
    Bench::populated_with(&[("TRUSTED_PROXIES", "1"), ("RATE_FACTOR", "1")])
}

async fn from(
    bench: &Bench,
    address: &str,
    (method, path): (Method, &str),
    secret: Option<&str>,
    body: Option<Value>,
) -> Answer {
    let mut request =
        Request::builder().method(method).uri(path).header("x-forwarded-for", address);
    if let Some(secret) = secret {
        request = request.header(header::AUTHORIZATION, format!("Bearer {secret}"));
    }
    let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
    let request = request.header(header::CONTENT_TYPE, "application/json").body(body);
    bench.send(request.unwrap()).await
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

/// Its code, and the secret that it keeps.
async fn television(bench: &Bench) -> (String, String) {
    let opened = bench.call(Method::POST, TV, None, None).await.expect(201);
    (text(&opened["code"]), text(&opened["secret"]))
}

async fn board(bench: &Bench, owner: &Person) -> String {
    let content = json!({"type": "departures", "place": {"type": "stops", "stopIds": ["tec:B"]}});
    let body = json!({"name": "Vitrine", "content": content});
    let made = bench.post_as(&owner.token, "/v1/me/boards", body).await.expect(201);
    format!("/v1/me/boards/{}", text(&made["id"]))
}

async fn connect(bench: &Bench, owner: &Person, board: &str, code: &str) -> Answer {
    let body = json!({"code": code, "name": "Comptoir"});
    bench.post_as(&owner.token, &format!("{board}/televisions"), body).await
}

/// The secret with which the television shows its board.
async fn fetch(bench: &Bench, waiting: &str) -> String {
    text(&bench.get_as(waiting, TV).await.expect(200)["secret"])
}

/// Path of a television that shows a board, and its secret.
async fn connected(bench: &Bench, owner: &Person, board: &str) -> (String, String) {
    let (code, waiting) = television(bench).await;
    let made = connect(bench, owner, board, &code).await.expect(201);
    let path = format!("{board}/televisions/{}", text(&made["id"]));
    (path, fetch(bench, &waiting).await)
}

async fn shows(bench: &Bench, secret: &str) -> u16 {
    bench.get_as(secret, "/v1/display").await.status.as_u16()
}

#[tokio::test]
async fn a_code_connects_the_television_that_shows_it() {
    let bench = Bench::populated();
    let shop = person(&bench, "shop", Kind::Merchant).await;
    let board = board(&bench, &shop).await;
    let (code, waiting) = television(&bench).await;
    assert_eq!((code.len(), waiting.len(), &waiting[..4]), (8, 47, "tvw_"));
    let answer = bench.get_as(&waiting, TV).await;
    assert_eq!(answer.headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(answer.expect(200), json!({"secret": null}));

    // As a person types it. Looking connects nothing.
    let typed = format!(" {}-{} ", code[..4].to_lowercase(), &code[4..]);
    let found = bench.post_as(&shop.token, CHECK, json!({"code": typed})).await.expect(200);
    assert_eq!((&found["code"], &found["sameNetwork"]), (&json!(code), &json!(true)));
    assert!(real_now() - found["waitingSince"].as_i64().unwrap() < 60);
    assert_eq!(bench.get_as(&waiting, TV).await.expect(200)["secret"], Value::Null);

    let made = connect(&bench, &shop, &board, &typed).await.expect(201);
    assert_eq!((&made["name"], &made["on"]), (&json!("Comptoir"), &json!(false)));
    // Nothing for the owner that opens the screen, and the code is used up.
    assert!(!made.to_string().contains("tv"));
    assert_eq!(connect(&bench, &shop, &board, &code).await.code(), "unknown_code");
    assert_eq!(
        bench.post_as(&shop.token, CHECK, json!({"code": code})).await.code(),
        "unknown_code"
    );

    // The answer was lost on its way: the television asks again, and the last one counts.
    let lost = fetch(&bench, &waiting).await;
    let secret = fetch(&bench, &waiting).await;
    assert!(secret.starts_with("tvd_") && lost != secret);
    assert_eq!((shows(&bench, &lost).await, shows(&bench, &waiting).await), (401, 401));
    let shown = bench.get_as(&secret, "/v1/display").await.expect(200);
    assert_eq!(shown["name"], "Vitrine");
    // Used once, there is no way back to the secret that waited.
    assert_eq!(bench.get_as(&waiting, TV).await.code(), "code_ended");
    assert_eq!(shows(&bench, &secret).await, 200);

    let mine = bench.get_as(&shop.token, &board).await.expect(200);
    let list = mine["televisions"].as_array().unwrap();
    assert_eq!((list.len(), &list[0]["on"], &mine["link"]), (1, &json!(true), &Value::Null));
    assert!(list[0]["lastUsedDate"].is_string());
    let export = bench.get_as(&shop.token, "/v1/me/export").await.expect(200);
    assert_eq!(export["boards"][0]["televisions"][0]["name"], "Comptoir");

    // The file has neither a code nor a secret.
    let path = format!("{board}/televisions/{}", text(&list[0]["id"]));
    drop((mine, export));
    bench.app.store(|s| s.compact()).await.unwrap();
    let file = std::fs::read(bench.dir.path().join("bus.db")).unwrap();
    let has = |text: &str| file.windows(text.len()).any(|part| part == text.as_bytes());
    assert!(has("Comptoir") && !has(&code) && !has(&secret[4..]) && !has(&waiting[4..]));

    bench.call(Method::DELETE, &path, Some(&shop.token), None).await.expect(204);
    assert_eq!(bench.get_as(&secret, "/v1/display").await.code(), "link_ended");
    bench.call(Method::DELETE, &path, Some(&shop.token), None).await.expect(404);
}

#[tokio::test]
async fn the_secrets_open_nothing_else() {
    let bench = Bench::populated();
    let shop = person(&bench, "shop", Kind::Merchant).await;
    let other = person(&bench, "other", Kind::Merchant).await;
    let plain = person(&bench, "plain", Kind::User).await;
    let own = board(&bench, &shop).await;
    let (path, secret) = connected(&bench, &shop, &own).await;
    let (code, waiting) = television(&bench).await;
    for secret in [&secret, &waiting] {
        for (method, path) in [
            (Method::GET, "/v1/me"),
            (Method::GET, "/v1/me/boards"),
            (Method::DELETE, &*path),
            (Method::POST, CHECK),
            (Method::GET, "/v1/admin/log"),
        ] {
            let body = Some(json!({"code": code}));
            bench.call(method, path, Some(secret), body).await.expect(401);
        }
    }
    // Neither stands for the other, nor for a link, and an address opens nothing.
    assert_eq!(shows(&bench, &waiting).await, 401);
    bench.get_as(&secret, TV).await.expect(401);
    assert_eq!(shows(&bench, &secret.replace("tvd_", "dsp_")).await, 401);
    for path in [format!("{TV}?secret={waiting}"), format!("/v1/display?secret={secret}")] {
        bench.get(&path).await.expect(401);
    }
    // Knowing the code is not enough to receive the board.
    let connected = connect(&bench, &shop, &own, &code).await.expect(201);
    bench.get_as(&code, TV).await.expect(401);
    drop(connected);

    // Someone else's board, someone else's television, and an account without boards.
    let (code, _) = television(&bench).await;
    connect(&bench, &other, &own, &code).await.expect(404);
    bench.call(Method::DELETE, &path, Some(&other.token), None).await.expect(404);
    let theirs = board(&bench, &other).await;
    let crossed = format!("{theirs}/televisions/{}", path.rsplit('/').next().unwrap());
    for person in [&other, &shop] {
        bench.call(Method::DELETE, &crossed, Some(&person.token), None).await.expect(404);
    }
    connect(&bench, &plain, &own, &code).await.expect(403);
    bench.post_as(&plain.token, CHECK, json!({"code": code})).await.expect(403);
    bench.post(CHECK, json!({"code": code})).await.expect(401);
    assert_eq!(shows(&bench, &secret).await, 200);
    // All these refusals left the code as it was.
    connect(&bench, &other, &theirs, &code).await.expect(201);
}

/// Two shops type the same code, or one shop taps twice: one television, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_code_for_two_people_at_once() {
    let bench = Bench::populated();
    let (a, b) = (
        person(&bench, "ann", Kind::Merchant).await,
        person(&bench, "bob", Kind::Administration).await,
    );
    let (of_a, of_b) = (board(&bench, &a).await, board(&bench, &b).await);
    for _ in 0..10 {
        let (code, waiting) = television(&bench).await;
        let all = tokio::join!(
            connect(&bench, &a, &of_a, &code),
            connect(&bench, &b, &of_b, &code),
            connect(&bench, &b, &of_b, &code),
            connect(&bench, &a, &of_a, &code),
        );
        let mut statuses = [all.0, all.1, all.2, all.3].map(|answer| answer.status.as_u16());
        statuses.sort_unstable();
        assert_eq!(statuses, [201, 404, 404, 404]);
        let secret = fetch(&bench, &waiting).await;
        assert_eq!(shows(&bench, &secret).await, 200);
        for board in [(&a, &of_a), (&b, &of_b)] {
            let list = bench.get_as(&board.0.token, board.1).await.expect(200);
            for one in list["televisions"].as_array().unwrap() {
                let path = format!("{}/televisions/{}", board.1, text(&one["id"]));
                bench.call(Method::DELETE, &path, Some(&board.0.token), None).await.expect(204);
            }
        }
    }
}

#[tokio::test]
async fn an_account_has_a_few_televisions_and_keeps_the_code_when_full() {
    let bench = Bench::populated();
    let town = person(&bench, "town", Kind::Administration).await;
    let shop = person(&bench, "shop", Kind::Merchant).await;
    let own = board(&bench, &shop).await;
    let mut paths = Vec::new();
    for _ in 0..10 {
        paths.push(connected(&bench, &shop, &own).await.0);
    }
    let (code, _) = television(&bench).await;
    assert_eq!(connect(&bench, &shop, &own, &code).await.code(), "conflict");
    bench.call(Method::DELETE, &paths[0], Some(&shop.token), None).await.expect(204);
    connect(&bench, &shop, &own, &code).await.expect(201);

    // The limits of a lower kind hold for what was made before.
    let theirs = board(&bench, &town).await;
    let mut secrets = Vec::new();
    for _ in 0..12 {
        secrets.push(connected(&bench, &town, &theirs).await.1);
    }
    let set = async |kind| {
        let act = Act { at: real_now(), admin: "operator".into(), reason: String::new() };
        let id = town.id.clone();
        bench.app.store(move |s| s.set_kind(&id, kind, &act)).await.unwrap();
    };
    set(Kind::Merchant).await;
    for (index, secret) in secrets.iter().enumerate() {
        assert_eq!(shows(&bench, secret).await, if index < 10 { 200 } else { 401 }, "{index}");
    }
    set(Kind::User).await;
    assert_eq!(shows(&bench, &secrets[0]).await, 401);
    // What a person has left can still be cut.
    let list = bench.get_as(&town.token, &theirs).await.expect(200);
    let path = format!("{theirs}/televisions/{}", text(&list["televisions"][0]["id"]));
    bench.call(Method::DELETE, &path, Some(&town.token), None).await.expect(204);
}

#[tokio::test]
async fn the_link_and_each_television_stop_apart() {
    let bench = Bench::populated();
    let shop = person(&bench, "shop", Kind::Merchant).await;
    let own = board(&bench, &shop).await;
    let link = format!("{own}/link");
    let make = || bench.call(Method::POST, &link, Some(&shop.token), None);
    let first = text(&make().await.expect(201)["secret"]);
    let (path, one) = connected(&bench, &shop, &own).await;
    let (_, two) = connected(&bench, &shop, &own).await;
    let second = text(&make().await.expect(201)["secret"]);
    let states = async || {
        let mut all = Vec::new();
        for secret in [&first, &second, &one, &two] {
            all.push(shows(&bench, secret).await);
        }
        all
    };
    assert_eq!(states().await, [401, 200, 200, 200], "another link");
    bench.call(Method::DELETE, &path, Some(&shop.token), None).await.expect(204);
    assert_eq!(states().await, [401, 200, 401, 200], "one television");
    bench.call(Method::DELETE, &link, Some(&shop.token), None).await.expect(204);
    assert_eq!(states().await, [401, 401, 401, 200], "no link");

    // Suspended and back, then the board itself goes.
    let suspend = |on: bool| {
        let act = Act { at: real_now(), admin: "operator".into(), reason: "x".into() };
        let id = shop.id.clone();
        bench.app.store(move |s| if on { s.suspend(&id, &act) } else { s.reactivate(&id, &act) })
    };
    suspend(true).await.unwrap();
    assert_eq!(shows(&bench, &two).await, 401);
    suspend(false).await.unwrap();
    assert_eq!(shows(&bench, &two).await, 200);
    // The television lets go by itself; doing it twice is no error.
    let (_, three) = connected_again(&bench, &own).await;
    for _ in 0..2 {
        bench.call(Method::DELETE, TV, Some(&three), None).await.expect(204);
    }
    assert_eq!((shows(&bench, &three).await, shows(&bench, &two).await), (401, 200));
    let id = shop.id.clone();
    bench.app.store(move |s| s.delete_user(&id)).await.unwrap();
    assert_eq!(shows(&bench, &two).await, 401);
    assert_eq!(count(&bench), 0);
}

/// After a suspension the sessions are over: a new one.
async fn connected_again(bench: &Bench, board: &str) -> (String, String) {
    let body = json!({"email": "shop@example.org", "password": common::passphrase("shop")});
    let session = bench.post("/v1/auth/login", body).await.expect(200);
    let (code, waiting) = television(bench).await;
    let body = json!({"code": code, "name": "Comptoir"});
    let token = text(&session["accessToken"]);
    let made = bench.post_as(&token, &format!("{board}/televisions"), body).await.expect(201);
    (text(&made["id"]), fetch(bench, &waiting).await)
}

fn count(bench: &Bench) -> i64 {
    let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
    db.query_row("SELECT COUNT(*) FROM televisions", [], |r| r.get(0)).unwrap()
}

#[tokio::test]
async fn codes_and_televisions_that_nobody_uses_go() {
    let bench = Bench::populated();
    let shop = person(&bench, "shop", Kind::Merchant).await;
    let own = board(&bench, &shop).await;
    let (code, waiting) = television(&bench).await;
    bench.app.television_codes.sweep(real_now() + 599);
    assert_eq!(bench.get_as(&waiting, TV).await.expect(200)["secret"], Value::Null);
    bench.app.television_codes.sweep(real_now() + 601);
    assert_eq!(bench.get_as(&waiting, TV).await.code(), "code_ended");
    assert_eq!(connect(&bench, &shop, &own, &code).await.code(), "unknown_code");

    // Connected and switched off at once: it has a day to come for its secret.
    let (code, waiting) = television(&bench).await;
    connect(&bench, &shop, &own, &code).await.expect(201);
    let (_, used) = connected(&bench, &shop, &own).await;
    let (_, old) = connected(&bench, &shop, &own).await;
    for secret in [&used, &old] {
        assert_eq!(shows(&bench, secret).await, 200);
    }
    bench.sql("UPDATE televisions SET created_at = created_at - 90000", []);
    bench.get_as(&waiting, TV).await.expect(401);
    let long_ago = local_day(real_now()) - 366;
    let sql = "UPDATE televisions SET used_day = ?1
        WHERE rowid = (SELECT MAX(rowid) FROM televisions)";
    bench.sql(sql, [long_ago]);
    jobs::maintain(&bench.app).await.unwrap();
    assert_eq!(count(&bench), 1);
    assert_eq!((shows(&bench, &used).await, shows(&bench, &old).await), (200, 401));
}

/// A television that is on keeps the account of its owner, and itself.
#[tokio::test]
async fn a_television_in_use_stays() {
    let bench = Bench::populated_with(&[("INACTIVE_ACCOUNT_DAYS", "100")]);
    let shop = person(&bench, "shop", Kind::Merchant).await;
    let own = board(&bench, &shop).await;
    let (_, secret) = connected(&bench, &shop, &own).await;
    bench.sql("UPDATE users SET last_active_day = 5", []);
    bench.sql("UPDATE televisions SET used_day = 5, created_at = 5", []);
    assert_eq!(shows(&bench, &secret).await, 200);
    jobs::maintain(&bench.app).await.unwrap();
    assert_eq!(shows(&bench, &secret).await, 200);
}

/// Codes are not guessed: a few tries for an account, then for an address, and the
/// right codes of the attacker give him nothing back.
#[tokio::test]
async fn guesses_are_counted() {
    let bench = strict();
    let mut shops = Vec::new();
    for name in ["ann", "bob", "cid", "dan", "eve"] {
        shops.push(person(&bench, name, Kind::Merchant).await);
    }
    let own = board(&bench, &shops[0]).await;
    let guess = async |shop: &Person, address: &str, path: &str| {
        let body = json!({"code": "22222222", "name": "x"});
        let call = (Method::POST, path);
        from(&bench, address, call, Some(&shop.token), Some(body)).await.status.as_u16()
    };
    let televisions = format!("{own}/televisions");
    let mut statuses = Vec::new();
    for i in 0..20 {
        // Looking and connecting are the same allowance, wherever they come from.
        let path = if i % 2 == 0 { CHECK } else { &*televisions };
        statuses.push(guess(&shops[0], &format!("192.0.2.{i}"), path).await);
    }
    assert_eq!(statuses.iter().filter(|status| **status == 404).count(), 10, "{statuses:?}");
    assert!(statuses[10..].iter().all(|status| *status == 429));
    let mut tried = 0;
    for shop in &shops[1..] {
        for _ in 0..10 {
            tried += u32::from(guess(shop, "198.51.100.7", CHECK).await == 404);
        }
    }
    assert_eq!(tried, 30, "accounts of one address");
    // A person who types well is never held.
    let opened = from(&bench, "203.0.113.5", (Method::POST, TV), None, None).await.expect(201);
    for _ in 0..40 {
        let call = (Method::POST, CHECK);
        let body = Some(json!({"code": opened["code"]}));
        let answer = from(&bench, "203.0.113.5", call, Some(&shops[4].token), body).await;
        assert_eq!(answer.expect(200)["sameNetwork"], true);
    }
}

#[tokio::test]
async fn televisions_that_wait_are_bounded() {
    let bench = strict();
    let ask = async |address: String| {
        from(&bench, &address, (Method::POST, TV), None, None).await.status.as_u16()
    };
    let mut opened = 0;
    for _ in 0..60 {
        opened += u32::from(ask("192.0.2.1".into()).await == 201);
    }
    assert_eq!(opened, 20, "one address");
    let mut opened = 0;
    for i in 0..250 {
        opened += u32::from(ask(format!("198.51.100.{i}")).await == 201);
    }
    assert_eq!(opened, 200, "one block of neighbours");
    assert_eq!(ask("203.0.113.9".into()).await, 201, "the others are served");
    assert_eq!(bench.app.television_codes.count(), 221);
    // An old secret costs a reading, and never a line in the database.
    let old = format!("tvw_{}", "A".repeat(43));
    let call = (Method::GET, TV);
    assert_eq!(from(&bench, "192.0.2.9", call, Some(&old), None).await.code(), "code_ended");
    assert_eq!(count(&bench), 0);
}

#[tokio::test]
async fn a_television_has_a_plain_name() {
    let bench = Bench::populated();
    let shop = person(&bench, "shop", Kind::Merchant).await;
    let own = board(&bench, &shop).await;
    let (code, _) = television(&bench).await;
    for name in ["", " ", "a\u{202e}b", &"x".repeat(61)] {
        let body = json!({"code": code, "name": name});
        bench.post_as(&shop.token, &format!("{own}/televisions"), body).await.expect(400);
    }
    connect(&bench, &shop, &own, &code).await.expect(201);
}
