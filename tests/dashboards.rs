//! Version 1.1: addresses, bodies, zones, commutes and dashboards.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::Method;
use bus_backend::core::time::{format_day, local_time_on, service_origin};
use bus_backend::modules::addresses::build::from_csv;
use bus_backend::modules::history::block::{Frame, Point};
use bus_backend::modules::statistics::model::{Measure, Quarter};
use bus_backend::modules::vehicles::frame::UNKNOWN_BYTE;
use bus_backend::testing::DAY;
use common::*;
use serde_json::{Value, json};

const CSV: &str = "EPSG:4326_lat,EPSG:4326_lon,address_id,box_number,house_number,municipality_id,\
municipality_name_de,municipality_name_fr,municipality_name_nl,postcode,postname_fr,postname_nl,\
street_id,streetname_de,streetname_fr,streetname_nl,region_code,status,EPSG:3812_x,EPSG:3812_y
50.4640,4.8650,1,,12,92094,,Namur,Namen,5000,Namur,,1,,Rue du Parc,,BE-WAL,current,0,0
50.4650,4.8660,2,,3,92094,,Namur,Namen,5000,Namur,,2,,Avenue du Parc,,BE-WAL,current,0,0
";

fn with_addresses() -> Bench {
    let bench = Bench::populated();
    from_csv(CSV.as_bytes(), &bench.dir.path().join("addresses.idx")).unwrap();
    bench
}

#[tokio::test]
async fn addresses_and_stops_are_found_together() {
    let without = Bench::populated();
    for (path, body) in [
        ("/v1/geocode", json!({"query": "rue du parc"})),
        ("/v1/geocode/reverse", json!({"lat": 50.46, "lon": 4.86})),
    ] {
        let answer = without.post(path, body).await;
        assert_eq!((answer.status.as_u16(), answer.code().as_str()), (503, "unavailable"));
    }
    let bench = with_addresses();
    let ask = async |body: Value| bench.post("/v1/geocode", body).await;
    let exact = ask(json!({"query": "12 rue du parc namur"})).await.expect(200);
    let first = &exact["items"][0];
    assert_eq!((&first["kind"], &first["postalCode"]), (&json!("address"), &json!("5000")));
    assert!((first["lat"].as_f64().unwrap() - 50.464).abs() < 1e-3 && first["stopId"].is_null());

    let kinds = |answer: &Value| -> Vec<String> {
        let items = answer["items"].as_array().unwrap();
        items.iter().map(|i| i["kind"].as_str().unwrap().to_owned()).collect()
    };
    let both = kinds(&ask(json!({"query": "parc"})).await.expect(200));
    assert!(both.contains(&"stop".to_owned()) && both.contains(&"street".to_owned()), "{both:?}");
    // Every name holds "Namur": neither kind takes all the places.
    let mixed = kinds(&ask(json!({"query": "namur", "limit": 4})).await.expect(200));
    assert!(mixed.len() <= 4 && mixed.contains(&"stop".to_owned()), "{mixed:?}");
    assert!(mixed.iter().any(|k| k != "stop"), "{mixed:?}");
    let stop = ask(json!({"query": "citadelle"})).await.expect(200);
    assert_eq!(stop["items"][0]["stopId"], "tec:s-e", "{stop}");

    assert_eq!(ask(json!({"query": "p"})).await.expect(200), json!({"items": []}));
    assert_eq!(ask(json!({"query": "x".repeat(201)})).await.code(), "bad_request");
    let nowhere = json!({"query": "parc", "near": {"lat": 95.0, "lon": 4.0}});
    assert_eq!(ask(nowhere).await.code(), "bad_request");

    let near = json!({"lat": 50.46401, "lon": 4.86502});
    let found = bench.post("/v1/geocode/reverse", near).await.expect(200);
    assert_eq!(found["item"]["kind"], "address");
    let far = json!({"lat": 50.0, "lon": 4.0});
    assert!(bench.post("/v1/geocode/reverse", far).await.expect(200)["item"].is_null());

    let config = bench.get("/v1/config").await.expect(200);
    let ids: Vec<&Value> =
        config["attributions"].as_array().unwrap().iter().map(|a| &a["id"]).collect();
    let networks = ["network:tec", "network:stib", "network:delijn", "network:sncb"];
    assert_eq!(ids[..4], networks);
    assert_eq!(ids[4..], ["addresses", "rails"]);
}

#[tokio::test]
async fn bodies_follow_the_rules_of_crowding() {
    let bench = Bench::populated();
    let handle = bench.handle("tec:1-A").await;
    let token = bench.token("anna").await;
    let report = |body: &str, lat: f64| json!({"vehicleHandle": handle, "body": body, "lat": lat, "lon": 4.014});
    const PATH: &str = "/v1/reports/body";
    let before = bench.get(&format!("/v1/vehicles/{handle}")).await.expect(200);
    assert_eq!(before["kind"], "bus");
    assert_eq!(before["body"], json!({"value": "unknown", "reports": 0}));

    assert_eq!(bench.post_as(&token, PATH, report("huge", 50.0)).await.code(), "bad_request");
    assert_eq!(bench.post_as(&token, PATH, report("standard", 50.1)).await.code(), "too_far");
    let gone = json!({"vehicleHandle": 1, "body": "midi"});
    assert_eq!(bench.post_as(&token, PATH, gone).await.code(), "no_vehicle");
    let anonymous = json!({"vehicleHandle": handle, "body": "midi"});
    assert_eq!(bench.post(PATH, anonymous).await.code(), "bad_request", "no device id");

    let told = bench.post_as(&token, PATH, report("articulated", 50.0)).await.expect(200);
    assert_eq!(told["positionChecked"], true);
    assert_eq!(told["body"], json!({"value": "articulated", "reports": 1}));
    let mut bench = bench;
    bench.positions(4.015, now() + 15);
    let handle = bench.handle("tec:1-A").await;
    let after = bench.get(&format!("/v1/vehicles/{handle}")).await.expect(200);
    assert_eq!(after["body"]["value"], "articulated");
    let state = bench.app.state();
    let position = state.vehicles.iter().position(|v| v.trip_id == "tec:1-A").unwrap();
    // The last byte but one of a record holds the flags; see `VehicleRecord`.
    assert_eq!(state.vehicles[position].body.value, 2);
}

/// One bus of R1 that goes east through B every quarter of an hour, on each day.
fn fill_history(bench: &Bench, days: std::ops::RangeInclusive<i32>) {
    for day in days {
        for quarter in 28..36 {
            let start = service_origin(day) + quarter * 900;
            let frame = |step: i64| Frame {
                time: (start + step * 30) as u32,
                points: vec![Point {
                    vehicle: 7,
                    lat5: 5_000_000,
                    lon5: 400_000 + step as i32 * 100,
                    time: 0,
                    delay: 60 * (quarter - 30) as i16,
                    bearing: UNKNOWN_BYTE,
                    flags: 0,
                }],
            };
            let routes = [(7, "tec:R1".to_owned())].into();
            bench.app.history.import(start, (0..30).map(frame).collect(), routes).unwrap();
        }
    }
    bench.app.history.index(0).unwrap();
}

fn zone(radius: f64, from: i64, to: i64) -> Value {
    json!({"center": {"lat": 50.0, "lon": 4.01}, "radiusMeters": radius, "from": from, "to": to})
}

#[tokio::test]
async fn a_zone_counts_passages_and_says_what_was_recorded() {
    let bench = Bench::new();
    fill_history(&bench, DAY - 9..=DAY - 1);
    let (from, to) = (local_time_on(DAY - 10, 0), local_time_on(DAY, 0));
    let ask = async |body: Value| bench.post("/v1/history/zone", body).await;
    let answer = ask(zone(300.0, from, to)).await.expect(200);
    // Each block is linked to the next: one vehicle a day, from 07:00 to 09:00,
    // which jumps back to the west at each quarter.
    // Counts are given to the nearest five, and not at all below five.
    assert_eq!((&answer["passages"], &answer["demo"]), (&json!(10), &json!(true)));
    assert_eq!(
        answer["vehiclesPerHour"],
        json!([
            {"hour": 7, "count": 10, "medianDelay": -120},
            {"hour": 8, "count": null, "medianDelay": null},
        ])
    );
    let days = answer["days"].as_array().unwrap();
    assert_eq!(days.len(), 9, "the first day was not recorded");
    assert_eq!(days[0]["date"], format_day(DAY - 9));
    assert_eq!((&days[0]["passages"], &days[0]["medianDelay"]), (&Value::Null, &Value::Null));
    assert_eq!(days[0]["observedShare"], 0.083);
    let share = answer["coverage"]["observedShare"].as_f64().unwrap();
    assert!((share - 0.075).abs() < 0.001, "{share}");
    assert_eq!(answer["routes"][0]["routeId"], "tec:R1");
    assert_eq!(answer["routes"][0]["onTimeShare"], 0.0);

    let mut other = zone(300.0, from, to);
    other["routes"] = json!(["tec:R2"]);
    let none = ask(other.clone()).await.expect(200);
    assert_eq!((&none["passages"], none["days"].as_array().unwrap().len()), (&Value::Null, 9));
    other["routes"] = json!((0..51).map(|i| i.to_string()).collect::<Vec<_>>());
    assert_eq!(ask(other).await.code(), "bad_request");
    for bad in [
        zone(99.0, from, to),
        zone(5_001.0, from, to),
        zone(300.0, to, from),
        zone(300.0, to - 31 * 86_400, to),
        zone(300.0, i64::MIN, i64::MAX),
        json!({"center": {"lat": 91.0, "lon": 4.0}, "radiusMeters": 300, "from": from, "to": to}),
        json!({"radiusMeters": 300}),
    ] {
        assert_eq!(ask(bad).await.code(), "bad_request");
    }
    // Nothing in the answer designates a trip or a vehicle.
    let text = answer.to_string();
    assert!(!text.contains("trip") && !text.contains("andle"));
}

#[tokio::test]
async fn frames_of_a_zone_hold_only_the_zone() {
    let bench = Bench::new();
    fill_history(&bench, DAY - 1..=DAY - 1);
    let start = service_origin(DAY - 1) + 28 * 900;
    let path = "/v1/history/zone/frames";
    let answer = bench.post(path, zone(300.0, start, start + 899)).await;
    assert_eq!(
        (answer.status.as_u16(), answer.headers["content-type"].to_str().unwrap()),
        (200, "application/octet-stream")
    );
    let (mut rest, mut vehicles) = (&answer.body[..], Vec::new());
    while !rest.is_empty() {
        let word = |bytes: &[u8]| u32::from_le_bytes(bytes[..4].try_into().unwrap());
        let length = word(rest) as usize;
        let frame = &rest[4..4 + length];
        vehicles.extend(frame[12..].as_chunks::<24>().0.iter().map(|r| word(r)));
        rest = &rest[4 + length..];
    }
    assert!((7..=9).contains(&vehicles.len()), "600 m at 72 m a step: {vehicles:?}");
    assert!(vehicles.iter().all(|v| *v == vehicles[0]) && vehicles[0] != 7);
    assert_eq!(bench.post(path, zone(300.0, start, start + 1_801)).await.code(), "bad_request");
    assert_eq!(Bench::new().post(path, zone(300.0, 0, 9)).await.code(), "not_found");
}

#[tokio::test]
async fn zones_and_commutes_belong_to_their_user() {
    let bench = Bench::populated();
    let (anna, ben) = (bench.token("anna").await, bench.token("ben").await);
    let place = json!({"name": " Home ", "center": {"lat": 50.123456789, "lon": 4.0}, "radiusMeters": 250.4});
    let way = json!({
        "name": "Work", "fromStopId": "tec:s-a", "toStopId": "tec:D", "routeIds": [], "days": [5, 1],
        "between": ["07:00", "08:30"],
    });
    for (path, body, limit, change) in [
        ("/v1/me/zones", place, 10, json!({"name": "Garden"})),
        ("/v1/me/commutes", way, 5, json!({"name": "Garden", "between": ["10:00", "11:00"]})),
    ] {
        assert_eq!(bench.get(path).await.code(), "unauthorized");
        let made = bench.post_as(&anna, path, body.clone()).await.expect(201);
        let one = format!("{path}/{}", made["id"].as_str().unwrap());
        let call = async |method: Method, who: &str, body: Option<Value>| {
            bench.call(method, &one, Some(who), body).await
        };
        assert_eq!(bench.get_as(&ben, path).await.expect(200), json!({"items": []}));
        assert_eq!(call(Method::PATCH, &ben, Some(change.clone())).await.code(), "not_found");
        assert_eq!(call(Method::DELETE, &ben, None).await.code(), "not_found");
        assert_eq!(bench.get_as(&anna, path).await.expect(200), json!({"items": [made]}));

        let changed = call(Method::PATCH, &anna, Some(change)).await.expect(200);
        assert_eq!((&changed["name"], &changed["id"]), (&json!("Garden"), &made["id"]));
        assert_eq!(
            call(Method::PATCH, &anna, Some(json!({"name": " "}))).await.code(),
            "bad_request"
        );
        for _ in 1..limit {
            bench.post_as(&anna, path, body.clone()).await.expect(201);
        }
        let full = bench.post_as(&anna, path, body.clone()).await;
        assert_eq!((full.status.as_u16(), full.code().as_str()), (409, "conflict"));
        bench.post_as(&ben, path, body).await.expect(201);
        call(Method::DELETE, &anna, None).await.expect(204);
        assert_eq!(call(Method::DELETE, &anna, None).await.code(), "not_found");
    }
    let list = bench.get_as(&ben, "/v1/me/zones").await.expect(200);
    let zone = &list["items"][0];
    assert_eq!((&zone["name"], &zone["radiusMeters"]), (&json!("Home"), &json!(250)));
    assert_eq!(zone["center"]["lat"], 50.12346);
    let list = bench.get_as(&ben, "/v1/me/commutes").await.expect(200);
    assert_eq!(list["items"][0]["days"], json!([1, 5]));
    assert_eq!(list["items"][0]["between"], json!(["07:00", "08:30"]));

    let good = json!({"name": "x", "fromStopId": "tec:A", "toStopId": "tec:D", "days": [1], "between": ["07:00", "08:00"]});
    for (field, value) in [
        ("name", json!("x".repeat(61))),
        ("fromStopId", json!("none")),
        ("fromStopId", json!("tec:D")),
        ("routeIds", json!(["none"])),
        ("days", json!([])),
        ("days", json!([8])),
        ("between", json!(["08:00", "07:00"])),
        ("between", json!(["7:00", "08:00"])),
        ("between", json!(["07:00"])),
        ("toStopId", Value::Null),
    ] {
        let mut bad = good.clone();
        bad[field] = value;
        assert_eq!(
            bench.post_as(&ben, "/v1/me/commutes", bad).await.code(),
            "bad_request",
            "{field}"
        );
    }
}

#[tokio::test]
async fn a_dashboard_starts_from_the_favourites() {
    let bench = Bench::populated();
    let anna = bench.token("anna").await;
    let put = async |path: &str, body: Value| {
        bench.call(Method::PUT, path, Some(&anna), Some(body)).await
    };
    let types = async || -> Vec<String> {
        let board = bench.get_as(&anna, "/v1/me/dashboard").await.expect(200);
        let list = board["widgets"].as_array().unwrap();
        list.iter().map(|w| w["type"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(types().await, ["disruptions", "contributions"]);
    put("/v1/me/favorites/route/tec:R1", json!({})).await.expect(200);
    put("/v1/me/favorites/stop/tec:s-b", json!({})).await.expect(200);
    let all =
        ["routePunctuality", "routeByHour", "stopReliability", "disruptions", "contributions"];
    assert_eq!(types().await, all);

    const PATH: &str = "/v1/me/dashboard";
    let widget =
        |id: &str, kind: &str, params: Value| json!({"id": id, "type": kind, "params": params});
    let mine = json!({"widgets": [widget("a", "routeByHour", json!({"routeId": "tec:R2"}))]});
    assert_eq!(put(PATH, mine.clone()).await.expect(200), mine);
    assert_eq!(bench.get_as(&anna, PATH).await.expect(200), mine);
    for bad in [
        json!({}),
        json!({"widgets": "none"}),
        json!({"widgets": [widget("a", "other", json!({}))]}),
        json!({"widgets": [widget("a", "routeByHour", json!({}))]}),
        json!({"widgets": [widget("a", "routeByHour", json!({"stopId": "tec:A"}))]}),
        json!({"widgets": [widget("", "disruptions", json!({}))]}),
        json!({"widgets": [widget("a", "disruptions", json!({})), widget("a", "disruptions", json!({}))]}),
    ] {
        assert_eq!(put(PATH, bad.clone()).await.code(), "bad_request", "{bad}");
    }
    let many: Vec<Value> =
        (0..13).map(|i| widget(&i.to_string(), "disruptions", json!({}))).collect();
    let answer = put(PATH, json!({"widgets": many})).await;
    assert_eq!((answer.status.as_u16(), answer.code().as_str()), (409, "conflict"));
    // An empty one is a choice too.
    put(PATH, json!({"widgets": []})).await.expect(200);
    assert!(types().await.is_empty());
}

/// Each weekday, the bus of 08:00 reaches D three minutes late.
fn fill_statistics(bench: &Bench) {
    let measure = |stop: &str, minute, delay, main| Measure {
        stop: stop.into(),
        route: "tec:R1".into(),
        minute,
        delay,
        main,
    };
    let quarters: Vec<(i64, Quarter)> = (DAY - 20..DAY)
        .map(|day| {
            let measures = vec![
                measure("tec:B", 482, Some(60), false),
                measure("tec:C", 484, if day == DAY - 1 { None } else { Some(120) }, true),
                measure("tec:D", 486, Some(180), false),
            ];
            let crowding = [("tec:R1".to_owned(), [1, 0, 1])].into();
            let steps = (1 << 30) - 1;
            (service_origin(day) + 8 * 3_600, Quarter { steps, measures, crowding })
        })
        .collect();
    bench.app.stats.write(&quarters).unwrap();
}

#[tokio::test]
async fn every_widget_has_its_figures() {
    let bench = Bench::new();
    fill_statistics(&bench);
    fill_history(&bench, DAY - 9..=DAY - 1);
    let bench = bench.populate();
    let (anna, ben) = (bench.token("anna").await, bench.token("ben").await);
    bench
        .call(Method::PUT, "/v1/me/favorites/route/tec:R1", Some(&anna), Some(json!({})))
        .await
        .expect(200);
    let area = json!({"name": "B", "center": {"lat": 50.0, "lon": 4.01}, "radiusMeters": 300});
    let area = bench.post_as(&anna, "/v1/me/zones", area).await.expect(201)["id"].clone();
    let way = json!({
        "name": "w", "fromStopId": "tec:s-a", "toStopId": "tec:s-d", "days": [1, 2, 3, 4, 5],
        "between": ["07:00", "08:10"],
    });
    let way = bench.post_as(&anna, "/v1/me/commutes", way).await.expect(201)["id"].clone();
    let board = json!({"widgets": [
        {"id": "w0", "type": "routePunctuality", "params": {"routeId": "tec:R1"}},
        {"id": "w1", "type": "routeByHour", "params": {"routeId": "tec:R1"}},
        {"id": "w2", "type": "stopReliability", "params": {"stopId": "tec:s-b"}},
        {"id": "w3", "type": "commute", "params": {"commuteId": way}},
        {"id": "w4", "type": "zoneActivity", "params": {"zoneId": area}},
        {"id": "w5", "type": "crowdingByHour", "params": {"routeId": "tec:R1"}},
        {"id": "w6", "type": "disruptions"},
        {"id": "w7", "type": "contributions"},
        {"id": "w8", "type": "routeByHour", "params": {"routeId": "tec:R2"}},
    ]});
    let data = async |who: &str, period: &str| {
        let path = format!("/v1/me/dashboard/data?period={period}");
        bench.get_as(who, &path).await
    };
    for who in [&anna, &ben] {
        bench
            .call(Method::PUT, "/v1/me/dashboard", Some(who), Some(board.clone()))
            .await
            .expect(200);
    }
    let answer = data(&anna, "30d").await.expect(200);
    assert_eq!((&answer["feedTime"], &answer["demo"]), (&json!(now()), &json!(true)));
    let w = &answer["widgets"];
    let samples: Vec<u64> =
        w.as_array().unwrap().iter().map(|w| w["sample"].as_u64().unwrap()).collect();
    // 20 days of which 14 are weekdays; 9 days of positions, and the bus of now.
    assert_eq!(samples, [19, 19, 20, 14, 10, 40, 20, 0, 0]);
    assert_eq!(w[0]["data"]["onTimeShare"], 1.0);
    assert_eq!(w[0]["data"]["networkOnTimeShare"], 1.0);
    assert_eq!(w[0]["data"]["days"].as_array().unwrap().len(), 20);
    assert_eq!(
        w[1]["data"]["hours"],
        json!([
            {"hour": 8, "passages": 19, "medianDelay": 120, "p90Delay": 120},
        ])
    );
    assert_eq!(
        (&w[2]["data"]["medianDelay"], &w[2]["data"]["routes"][0]["routeId"]),
        (&json!(60), &json!("tec:R1"))
    );
    let commute = &w[3]["data"];
    assert_eq!((&commute["usualDelay"], &commute["cancelledShare"]), (&json!(180), &json!(0.0)));
    assert_eq!(
        (&commute["departureFor90"], &commute["arriveBy"]),
        (&json!("08:00"), &json!("08:10"))
    );
    assert_eq!(
        (&commute["departureSample"], &commute["departureRouteId"]),
        (&json!(14), &json!("tec:R1"))
    );
    assert_eq!(w[4]["data"]["passages"], 10);
    assert_eq!(
        w[5]["data"]["hours"][0],
        json!({"hour": 8, "reports": 40, "seats": 20, "standing": 0, "full": 20})
    );
    assert_eq!(
        w[6]["data"],
        json!({"cancelled": 1, "alerts": 1, "routes": [{"routeId": "tec:R1", "cancelled": 1, "alerts": 1}]})
    );
    assert_eq!(
        w[7]["data"],
        json!({"reports": 0, "confirmed": 0, "confirmations": 0, "points": 0})
    );
    assert_eq!((&w[7]["coverage"], &w[8]["data"]), (&Value::Null, &Value::Null));
    assert!(w[8]["coverage"]["observedShare"].as_f64().unwrap() > 0.0);

    // The same widgets of someone else say nothing about the zone and the way.
    let other = data(&ben, "30d").await.expect(200);
    for i in [3, 4] {
        let widget = &other["widgets"][i];
        assert_eq!(
            (&widget["sample"], &widget["data"], &widget["coverage"]),
            (&json!(0), &Value::Null, &Value::Null)
        );
    }
    assert_eq!(data(&anna, "7d").await.expect(200)["widgets"][0]["sample"], 5);
    assert_eq!(data(&anna, "12m").await.expect(200)["widgets"][0]["sample"], 19);
    assert_eq!(data(&anna, "1d").await.code(), "bad_request");
    let anonymous = bench.get("/v1/me/dashboard/data?period=7d").await;
    assert_eq!(anonymous.code(), "unauthorized");
}

#[tokio::test]
async fn costly_requests_are_limited() {
    let bench = Bench::populated_with(&[("RATE_FACTOR", "1")]);
    let anna = bench.token("anna").await;
    let mut last = 0;
    for _ in 0..31 {
        last = bench.post("/v1/history/zone", zone(300.0, now() - 60, now())).await.status.as_u16();
    }
    assert_eq!(last, 429);
    for _ in 0..11 {
        last = bench.get_as(&anna, "/v1/me/dashboard/data?period=7d").await.status.as_u16();
    }
    assert_eq!(last, 429);
}

/// What is replayed never enters the files of what is measured.
#[tokio::test]
async fn replayed_and_real_statistics_are_apart() {
    let replay = Bench::populated();
    assert!(replay.dir.path().join("demo/history").is_dir());
    assert!(!replay.dir.path().join("history").exists());
    let settings = [("FEED_MODE", "live"), ("BMC_PARTNER_KEY", "test-value")];
    let live = Bench::populated_with(&settings);
    assert!(!live.dir.path().join("demo").exists());
    assert_eq!(live.get("/v1/history/range").await.expect(200)["demo"], false);
    let handle = live.handle("tec:1-A").await;
    let token = live.token("anna").await;
    for level in [3, 1] {
        let place = (50.0, 4.014);
        let report =
            json!({"vehicleHandle": handle, "level": level, "lat": place.0, "lon": place.1});
        live.post_as(&token, "/v1/reports/crowding", report).await.expect(200);
    }
    live.app.stats.flush().unwrap();
    let hours = live.app.stats.hours(DAY).unwrap();
    assert_eq!(hours.route("tec:R1").unwrap()[&8].1, [0, 0, 1], "one voice, counted once");
    assert_eq!(hours.steps[8], 1);
}
