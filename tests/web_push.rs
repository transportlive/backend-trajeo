//! Browsers that ask for notifications. No push service is called.

mod common;

use axum::http::Method;
use bus_backend::core::clock::Clock;
use bus_backend::modules::notifications::push::{Outcome, PushMessage, PushSender, SendFuture};
use common::Bench;
use serde_json::{Value, json};

/// Says that browsers may subscribe.
struct WithBrowsers;

impl PushSender for WithBrowsers {
    fn send<'a>(&'a self, messages: &'a [PushMessage]) -> SendFuture<'a> {
        Box::pin(async { Ok(vec![Outcome::Accepted; messages.len()]) })
    }

    fn web_key(&self) -> Option<&str> {
        Some("public")
    }
}

#[tokio::test]
async fn a_browser_is_registered_only_with_a_known_push_service() {
    // Made at each run: a key and a secret that nobody has.
    let key = bus_backend::modules::notifications::web::vapid::new_key().unwrap();
    let vapid = bus_backend::modules::notifications::web::vapid::Vapid::new(&key, "mailto:a@b.c");
    let public = vapid.unwrap().public().to_owned();
    let subscription = |endpoint: &str| {
        json!({"platform": "web", "subscription": {"endpoint": endpoint, "expirationTime": null,
            "keys": {"p256dh": public, "auth": "AAAAAAAAAAAAAAAAAAAAAA=="}}})
    };
    let good = subscription("https://fcm.googleapis.com/fcm/send/abc");
    let without = Bench::new();
    let anna = without.token("anna").await;
    let config = without.get("/v1/config").await.expect(200);
    assert_eq!(config["webPushKey"], Value::Null);
    let refused = without.post_as(&anna, "/v1/me/devices", good.clone()).await;
    assert_eq!(refused.code(), "feature_disabled");

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_string_lossy().into_owned();
    let config = bus_backend::core::config::Config::from_lookup(&|name| match name {
        "DATA_DIR" => Some(data.clone()),
        "RATE_FACTOR" => Some("1000".into()),
        _ => None,
    });
    let store = bus_backend::core::database::Database::open(&dir.path().join("bus.db")).unwrap();
    let (app, engine) = bus_backend::app::App::new(
        config.unwrap(),
        Clock::Fixed(common::now()),
        bus_backend::testing::line_timetable().into(),
        store.into(),
        Box::new(WithBrowsers),
    )
    .unwrap();
    let router = bus_backend::router::router(app.clone());
    let bench = Bench { app, engine, router, outbox: common::Outbox::default(), dir };
    let anna = bench.token("anna").await;
    assert_eq!(bench.get("/v1/config").await.expect(200)["webPushKey"], "public");
    let path = "/v1/me/devices";
    for bad in [
        subscription("https://127.0.0.1/x"),
        subscription("http://fcm.googleapis.com/x"),
        subscription("https://metadata.google.internal/x"),
        json!({"platform": "web", "pushToken": "ExponentPushToken[abcdefghijklmnop]"}),
        json!({"platform": "web"}),
        json!({"platform": "ios", "subscription": good["subscription"]}),
    ] {
        assert_eq!(bench.post_as(&anna, path, bad).await.code(), "bad_request");
    }
    bench.post_as(&anna, path, good.clone()).await.expect(204);
    bench.post_as(&anna, path, good.clone()).await.expect(204);
    let devices = |export: Value| export["devices"].as_array().unwrap().len();
    assert_eq!(devices(bench.get_as(&anna, "/v1/me/export").await.expect(200)), 1);
    bench.call(Method::DELETE, path, Some(&anna), Some(good)).await.expect(204);
    assert_eq!(devices(bench.get_as(&anna, "/v1/me/export").await.expect(200)), 0);
}
