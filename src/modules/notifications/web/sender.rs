//! Sends to the push services of the browsers.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use anyhow::Result;
use futures_util::stream::{self, StreamExt};
use reqwest::{StatusCode, header};
use serde_json::json;
use tokio::time::{Instant, timeout_at};
use tracing::warn;

use super::encryption::encrypt;
use super::subscription::Subscription;
use super::vapid::Vapid;
use crate::core::clock::real_now;
use crate::modules::notifications::push::{Outcome, PushMessage, PushSender, SendFuture};

/// Requests at the same time.
const AT_ONCE: usize = 16;
/// Time for all of them. The rest is tried again in the next pass.
const MOST_TIME: Duration = Duration::from_secs(25);
const REQUEST_TIME: Duration = Duration::from_secs(10);
/// The services down are left alone for the rest of the pass.
const MAX_FAILURES: u32 = 8;

pub struct WebSender {
    client: reqwest::Client,
    vapid: Vapid,
    /// Of the tests: receives what is meant for the push services.
    gateway: Option<String>,
}

/// One push service during a pass.
struct Service {
    authorization: String,
    /// In a row.
    failures: AtomicU32,
}

impl WebSender {
    /// `client` must not follow redirects: only known hosts are called.
    pub fn new(client: reqwest::Client, private_key: &str, contact: &str) -> Result<Self> {
        Ok(Self { client, vapid: Vapid::new(private_key, contact)?, gateway: None })
    }

    /// `Err` holds the reason, which never says the address.
    async fn post(
        &self,
        to: &Subscription,
        message: &PushMessage,
        authorization: &str,
    ) -> Result<StatusCode, String> {
        let text = json!({
            "title": message.title, "body": message.body, "data": message.data
        });
        let body = encrypt(text.to_string().as_bytes(), &to.key, &to.auth);
        let body = body.map_err(|error| error.to_string())?;
        let url = match &self.gateway {
            Some(gateway) => format!("{gateway}{}", to.endpoint.path()),
            None => to.endpoint.to_string(),
        };
        let request = self
            .client
            .post(url)
            .timeout(REQUEST_TIME)
            .header(header::AUTHORIZATION, authorization)
            .header(header::CONTENT_ENCODING, "aes128gcm")
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header("TTL", message.ttl)
            .header("Urgency", "high")
            .body(body);
        // The body of the answer is not read.
        let answer = request.send().await.map_err(|error| error.without_url().to_string())?;
        Ok(answer.status())
    }

    async fn send_one(
        &self,
        message: &PushMessage,
        target: Option<Subscription>,
        services: &HashMap<String, Service>,
        end: Instant,
    ) -> Outcome {
        let Some(target) = target else { return Outcome::DeadToken };
        let service = &services[&target.endpoint.origin().ascii_serialization()];
        if service.failures.load(Relaxed) >= MAX_FAILURES || Instant::now() >= end {
            return Outcome::Unsent;
        }
        let request = self.post(&target, message, &service.authorization);
        let outcome = match timeout_at(end, request).await {
            Ok(Ok(status)) => {
                let outcome = outcome(status);
                if matches!(outcome, Outcome::Unsent | Outcome::Failed) {
                    warn!(status = status.as_u16(), "message refused by the service of a browser");
                }
                outcome
            }
            Ok(Err(reason)) => {
                warn!(reason, "push service of a browser not reached");
                Outcome::Unsent
            }
            // Perhaps received: repeating it would be worse than losing it.
            Err(_) => return Outcome::Failed,
        };
        if outcome == Outcome::Unsent {
            service.failures.fetch_add(1, Relaxed);
        } else {
            service.failures.store(0, Relaxed);
        }
        outcome
    }
}

fn outcome(status: StatusCode) -> Outcome {
    match status {
        s if s.is_success() => Outcome::Accepted,
        // The browser unsubscribed, or was removed.
        StatusCode::NOT_FOUND | StatusCode::GONE => Outcome::DeadToken,
        s if s == StatusCode::TOO_MANY_REQUESTS || s.is_server_error() => Outcome::Unsent,
        // Also 401 and 403: our key is not the one of the subscription.
        _ => Outcome::Failed,
    }
}

impl PushSender for WebSender {
    fn send<'a>(&'a self, messages: &'a [PushMessage]) -> SendFuture<'a> {
        Box::pin(async move {
            let (now, end) = (real_now(), Instant::now() + MOST_TIME);
            let targets: Vec<Option<Subscription>> =
                messages.iter().map(|m| Subscription::from_token(&m.to)).collect();
            // One signature for each service.
            let mut signed: HashMap<String, Service> = HashMap::new();
            for target in targets.iter().flatten() {
                let origin = target.endpoint.origin().ascii_serialization();
                if let Entry::Vacant(place) = signed.entry(origin) {
                    let authorization = self.vapid.authorization(place.key(), now)?;
                    place.insert(Service { authorization, failures: 0.into() });
                }
            }
            let mut work = Vec::with_capacity(messages.len());
            for (message, target) in messages.iter().zip(targets) {
                work.push(self.send_one(message, target, &signed, end));
            }
            Ok(stream::iter(work).buffered(AT_ONCE).collect().await)
        })
    }

    fn web_key(&self) -> Option<&str> {
        Some(self.vapid.public())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use aws_lc_rs::agreement::{ECDH_P256, PrivateKey};
    use axum::body::Bytes;
    use axum::extract::Path;
    use axum::http::HeaderMap;
    use axum::routing::post;
    use base64::Engine;
    use base64::prelude::BASE64_URL_SAFE_NO_PAD;
    use serde_json::Value;

    use super::*;
    use crate::modules::notifications::web::encryption::decrypt;
    use crate::modules::notifications::web::vapid::new_key;

    type Received = Arc<Mutex<Vec<(u16, HeaderMap, Bytes)>>>;

    /// A push service that answers the status in the address.
    async fn fake() -> (String, Received) {
        let received = Received::default();
        let inbox = received.clone();
        let answer = move |Path(status): Path<u16>, headers: HeaderMap, body: Bytes| async move {
            inbox.lock().unwrap().push((status, headers, body));
            StatusCode::from_u16(status).unwrap()
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let router = axum::Router::new().route("/{status}", post(answer));
        tokio::spawn(async move { axum::serve(listener, router).await });
        (url, received)
    }

    fn sender(gateway: &str) -> WebSender {
        let client = reqwest::Client::new();
        let key = new_key().unwrap();
        let mut sender = WebSender::new(client, &key, "mailto:owner@example.org").unwrap();
        sender.gateway = Some(gateway.to_owned());
        sender
    }

    struct Browser(PrivateKey, [u8; 16]);

    impl Browser {
        fn new() -> Self {
            Self(PrivateKey::generate(&ECDH_P256).unwrap(), [3; 16])
        }

        fn message(&self, status: u16) -> PushMessage {
            let key = self.0.compute_public_key().unwrap();
            let [key, auth] = [key.as_ref(), &self.1].map(|b| BASE64_URL_SAFE_NO_PAD.encode(b));
            let address = format!("https://fcm.googleapis.com/{status}");
            let subscription = Subscription::new(&address, &key, &auth).unwrap();
            PushMessage {
                to: subscription.to_token(),
                title: "Votre bus de 7 h 42 ne roule pas".into(),
                body: "Départ suivant".into(),
                data: json!({"type": "commute", "alertId": "abc"}),
                ttl: 900,
            }
        }
    }

    #[tokio::test]
    async fn a_browser_receives_what_only_it_can_read() {
        let (url, received) = fake().await;
        let browser = Browser::new();
        let sent = sender(&url).send(&[browser.message(201)]).await.unwrap();
        assert_eq!(sent, [Outcome::Accepted]);
        let received = received.lock().unwrap();
        let (_, headers, body) = &received[0];
        assert_eq!(headers["ttl"], "900");
        assert_eq!(headers["content-encoding"], "aes128gcm");
        assert!(headers["authorization"].to_str().unwrap().starts_with("vapid t="));
        assert!(!String::from_utf8_lossy(body).contains("bus"));
        let text: Value = serde_json::from_slice(&decrypt(body, &browser.0, &browser.1)).unwrap();
        assert_eq!(text["title"], "Votre bus de 7 h 42 ne roule pas");
        assert_eq!(text["data"]["alertId"], "abc");
    }

    #[tokio::test]
    async fn each_answer_has_its_consequence() {
        let (url, _) = fake().await;
        let browser = Browser::new();
        let mut list: Vec<PushMessage> =
            [201, 410, 404, 400, 403, 413, 429, 503].map(|s| browser.message(s)).into();
        list.push(PushMessage { to: "https://127.0.0.1/201#a.b".into(), ..list[0].clone() });
        use Outcome::*;
        assert_eq!(
            sender(&url).send(&list).await.unwrap(),
            [Accepted, DeadToken, DeadToken, Failed, Failed, Failed, Unsent, Unsent, DeadToken]
        );
    }

    #[tokio::test]
    async fn a_service_that_is_down_is_left_alone() {
        let (url, received) = fake().await;
        let browser = Browser::new();
        let list: Vec<PushMessage> = (0..500).map(|_| browser.message(503)).collect();
        let outcomes = sender(&url).send(&list).await.unwrap();
        assert!(outcomes.iter().all(|o| *o == Outcome::Unsent));
        assert!(received.lock().unwrap().len() < 40);
        // Nothing answers at all.
        let outcomes = sender("http://127.0.0.1:1").send(&list[..20]).await.unwrap();
        assert!(outcomes.iter().all(|o| *o == Outcome::Unsent));
    }
}
