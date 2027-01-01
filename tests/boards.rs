//! Boards and the screens that show them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::{Method, header};
use bus_backend::core::clock::real_now;
use bus_backend::core::time::local_day;
use bus_backend::jobs;
use bus_backend::modules::accounts::model::{Act, Kind};
use common::{Answer, Bench};
use serde_json::{Value, json};

async fn owner(bench: &Bench, name: &str, kind: Kind) -> String {
    let session = bench.register(name).await;
    let id = session["user"]["id"].as_str().unwrap().to_owned();
    let act = Act { at: real_now(), admin: "operator".into(), reason: String::new() };
    bench.app.store(move |s| s.set_kind(&id, kind, &act)).await.unwrap();
    session["accessToken"].as_str().unwrap().to_owned()
}

fn stops(ids: &[&str]) -> Value {
    json!({"type": "departures", "place": {"type": "stops", "stopIds": ids}})
}

fn around(lat: f64, lon: f64, radius: u32) -> Value {
    let place = json!({"type": "area", "lat": lat, "lon": lon, "radiusMeters": radius});
    json!({"type": "departures", "place": place})
}

async fn preview(bench: &Bench, token: &str, content: Value) -> Answer {
    bench.post_as(token, "/v1/me/boards/preview", json!({"content": content})).await
}

async fn data(bench: &Bench, token: &str, content: Value) -> Value {
    preview(bench, token, content).await.expect(200)["data"].clone()
}

/// Trip and stop of each departure.
fn listed(data: &Value) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let list = data["departures"].as_array().unwrap().iter();
    list.map(|d| (text(&d["tripId"]), text(&d["stopId"]))).collect()
}

fn pair(trip: &str, stop: &str) -> (String, String) {
    (format!("tec:{trip}"), format!("tec:{stop}"))
}

#[tokio::test]
async fn next_departures_by_stop_and_by_place() {
    let bench = Bench::populated();
    let shop = owner(&bench, "shop", Kind::Merchant).await;
    let shown = data(&bench, &shop, stops(&["tec:s-c"])).await;
    assert_eq!(shown["type"], "departures");
    // Both platforms of the station; the cancelled trip is told.
    let list = listed(&shown);
    assert_eq!(list[..3], [pair("1-A", "C"), pair("2-A", "C"), pair("4-A", "C2")], "{list:?}");
    let cancelled =
        shown["departures"].as_array().unwrap().iter().find(|d| d["tripId"] == "tec:2-A");
    assert_eq!(cancelled.unwrap()["cancelled"], true);
    // What a screen needs to draw them, without another request.
    let numbers: Vec<_> =
        shown["lines"].as_array().unwrap().iter().map(|l| &l["shortName"]).collect();
    assert_eq!(numbers, ["1", "2"]);
    assert_eq!(shown["stops"][0]["name"], "Namur Église");
    assert_eq!(shown["stops"][0]["distanceMeters"], Value::Null);

    // One bus passes B then C: it is told once, at the stop that comes first in the list.
    let shown = data(&bench, &shop, stops(&["tec:C", "tec:B"])).await;
    let list = listed(&shown);
    let trips: Vec<_> = list.iter().map(|(trip, _)| trip).collect();
    let mut distinct = trips.clone();
    distinct.dedup();
    assert_eq!(trips, distinct);
    assert!(list.iter().all(|(_, stop)| stop == "tec:C"), "{list:?}");

    // Around a place: the nearest stop, and how far it is.
    let shown = data(&bench, &shop, around(50.0, 4.011, 1_000)).await;
    let first = listed(&shown).into_iter().find(|(trip, _)| trip == "tec:2-A").unwrap();
    assert_eq!(first.1, "tec:B");
    let stop = shown["stops"].as_array().unwrap().iter().find(|s| s["id"] == "tec:B").unwrap();
    assert_eq!(stop["distanceMeters"], 100);
    let nothing = data(&bench, &shop, around(51.0, 3.0, 500)).await;
    assert_eq!(nothing["departures"], json!([]));

    let mut one_line = stops(&["tec:s-c"]);
    one_line["routeIds"] = json!(["tec:R2"]);
    let list = listed(&data(&bench, &shop, one_line).await);
    assert!(list.iter().all(|(_, stop)| stop == "tec:C2") && !list.is_empty());
    let mut trains = stops(&["tec:s-c"]);
    trains["kinds"] = json!(["train"]);
    assert_eq!(data(&bench, &shop, trains).await["departures"], json!([]));

    for (content, code) in [
        (stops(&["tec:Z"]), "unknown_stop"),
        (stops(&[]), "bad_request"),
        (around(50.0, 4.0, 1_001), "bad_request"),
        (around(50.0, 400.0, 500), "bad_request"),
        (json!({"type": "departures"}), "bad_request"),
    ] {
        assert_eq!(preview(&bench, &shop, content).await.code(), code);
    }
}

#[tokio::test]
async fn a_watch_tells_the_state_of_what_was_chosen() {
    let bench = Bench::populated();
    let town = owner(&bench, "town", Kind::Administration).await;
    let all = ["vehicles", "delays", "cancelled", "detours", "alerts", "departures", "punctuality"];
    let watch = |with: Value| {
        let mut content = json!({"type": "watch", "widgets": all});
        content.as_object_mut().unwrap().extend(with.as_object().unwrap().clone());
        content
    };
    let whole = data(&bench, &town, watch(json!({"carriers": ["tec"]}))).await;
    assert_eq!(whole["vehicles"]["total"], 2);
    assert_eq!(whole["vehicles"]["byCarrier"], json!([{"carrierId": "tec", "vehicles": 2}]));
    assert_eq!(whole["vehicles"]["near"], Value::Null);
    assert_eq!(whole["cancelled"]["count"], 1);
    let trip = &whole["cancelled"]["items"][0];
    assert_eq!((&trip["routeId"], &trip["from"]), (&json!("tec:R1"), &json!("Namur Gare")));
    assert_eq!(whole["alerts"]["items"][0]["header"], "Travaux");
    assert_eq!((&whole["detours"]["count"], &whole["punctuality"]), (&json!(0), &json!([])));

    // Some lines: the rest of the network does not count.
    let line = data(&bench, &town, watch(json!({"routeIds": ["tec:R2"]}))).await;
    assert_eq!((&line["vehicles"]["total"], &line["cancelled"]["count"]), (&json!(1), &json!(0)));
    assert_eq!(line["alerts"]["count"], 0);

    // A depot: a place, and lines that count wherever their vehicles are.
    let depot = |lines: Value| {
        let area = json!({"name": "Dépôt", "lat": 50.01, "lon": 4.02, "radiusMeters": 300});
        watch(json!({"area": area, "routeIds": lines}))
    };
    let picked = data(&bench, &town, depot(json!(["tec:R1", "tec:R2"]))).await;
    assert_eq!((&picked["vehicles"]["total"], &picked["vehicles"]["near"]), (&json!(2), &json!(1)));
    // No line stops there: without a choice, there is nothing to count.
    let place = data(&bench, &town, depot(json!([]))).await;
    assert_eq!(place["vehicles"]["total"], 0);

    let stop = data(&bench, &town, watch(json!({"stopIds": ["tec:s-b"]}))).await;
    assert_eq!((&stop["vehicles"]["total"], &stop["alerts"]["count"]), (&json!(1), &json!(1)));
    assert!(!listed(&stop).is_empty());

    // Nothing asked, nothing said; and never a vehicle in the totals.
    let few = json!({"type": "watch", "carriers": ["tec"], "widgets": ["vehicles", "delays"]});
    let few = data(&bench, &town, few).await;
    assert!(few.get("alerts").is_none() && few.get("departures").is_none());
    for word in ["handle", "vehicleId", "driver", "tripId"] {
        assert!(!few.to_string().contains(word), "{word}");
    }
    for (with, code) in [
        (json!({"carriers": ["sncf"]}), "bad_request"),
        (json!({"routeIds": ["tec:R9"]}), "unknown_line"),
        (json!({}), "bad_request"),
    ] {
        assert_eq!(preview(&bench, &town, watch(with)).await.code(), code);
    }
}

#[tokio::test]
async fn a_screen_only_has_the_secret_of_its_link() {
    let bench = Bench::populated();
    let shop = owner(&bench, "shop", Kind::Merchant).await;
    let other = owner(&bench, "other", Kind::Merchant).await;
    let mut content = stops(&["tec:B"]);
    content["theme"] = json!("dark");
    content["language"] = json!("nl");
    let body = json!({"name": " Vitrine ", "content": content});
    let made = bench.post_as(&shop, "/v1/me/boards", body).await.expect(201);
    assert_eq!((&made["name"], &made["link"]), (&json!("Vitrine"), &Value::Null));
    let path = format!("/v1/me/boards/{}", made["id"].as_str().unwrap());
    let link = format!("{path}/link");
    let make = |token: String| {
        let (bench, link) = (&bench, &link);
        async move { bench.call(Method::POST, link, Some(&token), None).await }
    };
    // The board of someone else does not exist.
    make(other.clone()).await.expect(404);
    bench.get_as(&other, &path).await.expect(404);
    for (method, path) in [(Method::DELETE, &path), (Method::DELETE, &link)] {
        bench.call(method, path, Some(&other), None).await.expect(404);
    }
    let body = json!({"name": "x", "content": stops(&["tec:B"])});
    bench.call(Method::PUT, &path, Some(&other), Some(body)).await.expect(404);

    let first = make(shop.clone()).await.expect(201)["secret"].as_str().unwrap().to_owned();
    assert!(first.starts_with("dsp_") && first.len() == 47);
    let answer = bench.get_as(&first, "/v1/display").await;
    assert_eq!(answer.headers[header::CACHE_CONTROL], "no-store");
    let shown = answer.expect(200);
    assert_eq!((&shown["name"], &shown["theme"]), (&json!("Vitrine"), &json!("dark")));
    assert_eq!(shown["language"], "nl");
    assert!(!shown["data"]["departures"].as_array().unwrap().is_empty());
    let mine = bench.get_as(&shop, &path).await.expect(200);
    assert_eq!(mine["link"]["on"], true);
    assert!(!mine.to_string().contains(&first[4..]), "told once");

    // It opens that board, to read it, and nothing else.
    for (method, path) in [
        (Method::GET, "/v1/me"),
        (Method::GET, "/v1/me/boards"),
        (Method::PUT, &*path),
        (Method::POST, &*link),
        (Method::GET, "/v1/admin/log"),
    ] {
        bench.call(method, path, Some(&first), Some(json!({}))).await.expect(401);
    }
    bench.call(Method::POST, "/v1/display", Some(&first), None).await.expect(405);
    // Only the header counts, and a session is not a link.
    bench.get(&format!("/v1/display?secret={first}")).await.expect(401);
    bench.get_as(&shop, "/v1/display").await.expect(401);
    bench.get_as(&format!("dsp_{}", "A".repeat(43)), "/v1/display").await.expect(401);

    // The hash alone is kept.
    drop(mine);
    bench.app.store(|s| s.compact()).await.unwrap();
    let file = std::fs::read(bench.dir.path().join("bus.db")).unwrap();
    let has = |text: &str| file.windows(text.len()).any(|part| part == text.as_bytes());
    assert!(has("Vitrine") && !has(&first) && !has(&first[4..]));

    // Another link, and the first screen stops; then none.
    let second = make(shop.clone()).await.expect(201)["secret"].as_str().unwrap().to_owned();
    assert_eq!(bench.get_as(&first, "/v1/display").await.code(), "link_ended");
    bench.get_as(&second, "/v1/display").await.expect(200);
    bench.call(Method::DELETE, &link, Some(&shop), None).await.expect(204);
    assert_eq!(bench.get_as(&second, "/v1/display").await.code(), "link_ended");
    let third = make(shop.clone()).await.expect(201)["secret"].as_str().unwrap().to_owned();
    bench.call(Method::DELETE, &path, Some(&shop), None).await.expect(204);
    bench.get_as(&third, "/v1/display").await.expect(401);
}

/// An account that is not a merchant any more: its screens stop with it.
#[tokio::test]
async fn a_screen_follows_the_kind_of_its_owner() {
    let bench = Bench::populated();
    let town = owner(&bench, "town", Kind::Administration).await;
    let mut secrets = Vec::new();
    let watch = json!({"type": "watch", "carriers": ["tec"], "widgets": ["vehicles"]});
    for content in [stops(&["tec:B"]), watch] {
        let body = json!({"name": "x", "content": content});
        let made = bench.post_as(&town, "/v1/me/boards", body).await.expect(201);
        let path = format!("/v1/me/boards/{}/link", made["id"].as_str().unwrap());
        let link = bench.call(Method::POST, &path, Some(&town), None).await.expect(201);
        secrets.push(link["secret"].as_str().unwrap().to_owned());
    }
    let user = bench.app.store(|s| s.user_by_email("town@example.org")).await.unwrap().unwrap();
    for (kind, statuses) in [
        (Kind::Administration, [200, 200]),
        (Kind::Merchant, [200, 401]),
        (Kind::User, [401, 401]),
        (Kind::Administration, [200, 200]),
    ] {
        let act = Act { at: real_now(), admin: "operator".into(), reason: String::new() };
        let id = user.id.clone();
        bench.app.store(move |s| s.set_kind(&id, kind, &act)).await.unwrap();
        for (secret, status) in secrets.iter().zip(statuses) {
            bench.get_as(secret, "/v1/display").await.expect(status);
        }
        // Still there for their owner, who can delete them.
        let list = bench.get_as(&town, "/v1/me/boards").await.expect(200);
        assert_eq!(list["items"].as_array().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn an_account_has_a_few_boards_even_at_once() {
    let bench = Bench::populated();
    let shop = owner(&bench, "shop", Kind::Merchant).await;
    let body = || json!({"name": "x", "content": stops(&["tec:B"])});
    let make = || bench.post_as(&shop, "/v1/me/boards", body());
    let all = tokio::join!(make(), make(), make(), make(), make(), make(), make());
    let statuses = [all.0, all.1, all.2, all.3, all.4, all.5, all.6].map(|a| a.status.as_u16());
    assert_eq!(statuses.iter().filter(|s| **s == 201).count(), 5, "{statuses:?}");
    let list = bench.get_as(&shop, "/v1/me/boards").await.expect(200);
    assert_eq!((list["items"].as_array().unwrap().len(), &list["limit"]), (5, &json!(5)));
    for name in ["", " ", "a\u{202e}b", &"x".repeat(61)] {
        let body = json!({"name": name, "content": stops(&["tec:B"])});
        bench.post_as(&shop, "/v1/me/boards", body).await.expect(400);
    }
}

#[tokio::test]
async fn a_flood_on_one_link_is_held() {
    let bench = Bench::populated_with(&[("RATE_FACTOR", "1")]);
    let shop = owner(&bench, "shop", Kind::Merchant).await;
    let body = json!({"name": "x", "content": stops(&["tec:B"])});
    let made = bench.post_as(&shop, "/v1/me/boards", body).await.expect(201);
    let path = format!("/v1/me/boards/{}/link", made["id"].as_str().unwrap());
    let link = bench.call(Method::POST, &path, Some(&shop), None).await.expect(201);
    let secret = link["secret"].as_str().unwrap();
    let mut refused = 0;
    for _ in 0..80 {
        refused += u32::from(bench.get_as(secret, "/v1/display").await.status == 429);
    }
    assert!((10..=25).contains(&refused), "{refused}");
    let content = json!({"content": stops(&["tec:B"])});
    let mut refused = 0;
    for _ in 0..35 {
        let answer = bench.post_as(&shop, "/v1/me/boards/preview", content.clone()).await;
        refused += u32::from(answer.code() == "rate_limited");
    }
    assert!(refused > 0);
}

/// A screen that is on keeps the account of its owner; a link that nobody uses goes.
#[tokio::test]
async fn links_in_use_stay() {
    let bench = Bench::populated();
    let shop = owner(&bench, "shop", Kind::Merchant).await;
    let mut boards = Vec::new();
    for _ in 0..3 {
        let body = json!({"name": "x", "content": stops(&["tec:B"])});
        let made = bench.post_as(&shop, "/v1/me/boards", body).await.expect(201);
        let id = made["id"].as_str().unwrap().to_owned();
        let path = format!("/v1/me/boards/{id}/link");
        let link = bench.call(Method::POST, &path, Some(&shop), None).await.expect(201);
        boards.push((id, link["secret"].as_str().unwrap().to_owned()));
    }
    let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
    db.execute("UPDATE users SET last_active_day = 5", []).unwrap();
    bench.get_as(&boards[0].1, "/v1/display").await.expect(200);
    let day: i32 = db.query_row("SELECT last_active_day FROM users", [], |r| r.get(0)).unwrap();
    assert!((day - local_day(real_now())).abs() <= 1);
    let long_ago = local_day(real_now()) - 366;
    db.execute("UPDATE boards SET link_used_day = ?1 WHERE id = ?2", (long_ago, &boards[1].0))
        .unwrap();
    db.execute("UPDATE boards SET link_created_at = 0 WHERE id = ?1", [&boards[2].0]).unwrap();
    jobs::maintain(&bench.app).await.unwrap();
    for ((_, secret), status) in boards.iter().zip([200, 401, 401]) {
        bench.get_as(secret, "/v1/display").await.expect(status);
    }
    let list = bench.get_as(&shop, "/v1/me/boards").await.expect(200);
    assert_eq!(list["items"].as_array().unwrap().len(), 3, "the boards stay");
}

async fn link_of(bench: &Bench, owner: &str, content: Value) -> (String, String) {
    let body = json!({"name": "x", "content": content});
    let made = bench.post_as(owner, "/v1/me/boards", body).await.expect(201);
    let path = format!("/v1/me/boards/{}/link", made["id"].as_str().unwrap());
    let link = bench.call(Method::POST, &path, Some(owner), None).await.expect(201);
    (path, link["secret"].as_str().unwrap().to_owned())
}

/// L6. Whoever sees the screen learns the neighbourhood, not the address: two places in
/// the same square give the very same answer.
#[tokio::test]
async fn a_screen_does_not_tell_where_its_area_is_centred() {
    let bench = Bench::populated();
    let shop = owner(&bench, "shop", Kind::Merchant).await;
    let mut answers = Vec::new();
    for (lat, lon) in [(50.000_01, 4.009_7), (50.000_3, 4.010_2)] {
        let area = json!({"type": "area", "lat": lat, "lon": lon, "radiusMeters": 1000});
        let (_, secret) =
            link_of(&bench, &shop, json!({"type": "departures", "place": area})).await;
        let shown = bench.get_as(&secret, "/v1/display").await.expect(200);
        let distances: Vec<u64> = shown["data"]["stops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["distanceMeters"].as_u64().unwrap())
            .collect();
        assert!(!distances.is_empty() && distances.iter().all(|d| d % 50 == 0), "{distances:?}");
        answers.push(shown);
    }
    assert_eq!(answers[0], answers[1]);
}

/// L8. Others who have the link do not blank the screen of the shop.
#[tokio::test]
async fn a_link_that_was_spread_leaves_the_screen_on() {
    let bench = Bench::populated_with(&[("RATE_FACTOR", "1"), ("TRUSTED_PROXIES", "1")]);
    let shop = owner(&bench, "shop", Kind::Merchant).await;
    let (_, secret) = link_of(&bench, &shop, stops(&["tec:B"])).await;
    let from = |address: String| {
        let request = axum::http::Request::get("/v1/display")
            .header(header::AUTHORIZATION, format!("Bearer {secret}"))
            .header("x-forwarded-for", address)
            .body(axum::body::Body::empty())
            .unwrap();
        bench.send(request)
    };
    let mut refused = 0;
    for i in 0..320 {
        refused += u32::from(from(format!("192.0.2.{}", i % 4)).await.status == 429);
    }
    assert!(refused > 50, "each of them is held");
    for _ in 0..20 {
        from("198.51.100.1".into()).await.expect(200);
    }
}

/// L10. An administration that becomes a merchant shows as much as a merchant.
#[tokio::test]
async fn a_lower_kind_shows_fewer_screens() {
    let bench = Bench::populated();
    let town = owner(&bench, "town", Kind::Administration).await;
    let mut links = Vec::new();
    for _ in 0..8 {
        links.push(link_of(&bench, &town, stops(&["tec:B"])).await);
    }
    let user = bench.app.store(|s| s.user_by_email("town@example.org")).await.unwrap().unwrap();
    let act = Act { at: real_now(), admin: "operator".into(), reason: String::new() };
    bench.app.store(move |s| s.set_kind(&user.id, Kind::Merchant, &act)).await.unwrap();
    for (index, (path, secret)) in links.iter().enumerate() {
        let is_shown = index < 5;
        let status = if is_shown { 200 } else { 401 };
        bench.get_as(secret, "/v1/display").await.expect(status);
        let status = if is_shown { 201 } else { 409 };
        bench.call(Method::POST, path, Some(&town), None).await.expect(status);
    }
}
