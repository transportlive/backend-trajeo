//! Commutes with many lines, as at a large railway station.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fmt::Write;

use axum::http::Method;
use bus_backend::core::clock::Clock;
use bus_backend::testing::{carriers, fixture, network_of};
use common::{Bench, now};
use serde_json::{Value, json};

fn many_routes() -> Bench {
    let mut files = fixture();
    let routes = files.get_mut("routes.txt").unwrap();
    for number in 0..250 {
        writeln!(routes, "3,gr:tec:LONG{number:03}-123456789012,{number},Other,,").unwrap();
    }
    Bench::of(&[], Clock::Fixed(now()), network_of(files).0, carriers()).populate()
}

#[tokio::test]
async fn a_commute_holds_two_hundred_routes() {
    let bench = many_routes();
    let anna = bench.token("anna").await;
    let list = |count: usize| -> Vec<String> {
        let others = (0..count - 1).map(|n| format!("tec:LONG{n:03}-123456789012"));
        others.chain(["tec:R1".to_owned()]).collect()
    };
    let way = |routes: Vec<String>| {
        json!({
            "name": "Work", "fromStopId": "tec:s-a", "toStopId": "tec:D", "routeIds": routes,
            "days": [1, 2, 3, 4, 5, 6, 7], "between": ["00:00", "23:59"],
        })
    };
    let path = "/v1/me/commutes";
    assert_eq!(bench.post_as(&anna, path, way(list(201))).await.code(), "bad_request");
    let full = bench.post_as(&anna, path, way(list(200))).await.expect(201);
    assert_eq!(full["routeIds"], json!(list(200)));
    let alone = bench.post_as(&anna, path, way(vec!["tec:R1".into()])).await.expect(201);
    // Neither the storage nor the export cuts the list.
    let export = bench.get_as(&anna, "/v1/me/export").await.expect(200);
    assert_eq!(export["commutes"][0], full);

    let widget = |id: &str, commute: &Value| json!({"id": id, "type": "commute", "params": {"commuteId": commute["id"]}});
    let board = json!({"widgets": [widget("a", &full), widget("b", &alone)]});
    bench.call(Method::PUT, "/v1/me/dashboard", Some(&anna), Some(board)).await.expect(200);
    let data = bench.get_as(&anna, "/v1/me/dashboard/data?period=30d").await.expect(200);
    let widgets = &data["widgets"];
    // The routes that do not serve both stops change nothing.
    assert_eq!(
        (&widgets[0]["sample"], &widgets[0]["data"]),
        (&widgets[1]["sample"], &widgets[1]["data"])
    );
}
