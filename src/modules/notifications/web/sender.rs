//! Sends to the push services of the browsers.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};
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
/// A service that fails for this many accounts in a row is down: it is left alone for the
/// rest of the pass. Below, only the subscriptions that fail are: whoever registers some
/// that always fail must not stop the messages of the others.
const MAX_FAILING: usize = 5;

pub struct WebSender {
    client: reqwest::Client,
    vapid: Vapid,
    /// Of the tests: receives what is meant for the push services.
    gateway: Option<String>,
    /// Accounts whose last message failed, with the pass: who failed last comes last.
    late: Mutex<Late>,
}

#[derive(Default)]
struct Late {
    pass: u64,
    accounts: HashMap<String, u64>,
}

/// Then all of them are forgotten: only an order is lost.
const MOST_LATE: usize = 20_000;

/// One push service during a pass.
struct Service {
    authorization: String,
    failing: Mutex<Failing>,
}

#[derive(Default)]
struct Failing {
    /// Since the last message that it took.
    accounts: HashSet<String>,
    /// Tokens of the subscriptions that failed in this pass.
    tokens: HashSet<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Service {
    fn is_left_alone(&self, message: &PushMessage) -> bool {
        let failing = lock(&self.failing);
        failing.accounts.len() >= MAX_FAILING || failing.tokens.contains(&message.to)
    }

    fn note(&self, message: &PushMessage, outcome: Outcome) {
        let mut failing = lock(&self.failing);
        match outcome {
            Outcome::Unsent => {
                failing.accounts.insert(message.user.clone());
                failing.tokens.insert(message.to.clone());
            }
            _ => failing.accounts.clear(),
        }
    }
}

impl WebSender {
    /// `client` must not follow redirects: only known hosts are called.
    pub fn new(client: reqwest::Client, private_key: &str, contact: &str) -> Result<Self> {
        Ok(Self {
            client,
            vapid: Vapid::new(private_key, contact)?,
            gateway: None,
            late: Mutex::default(),
        })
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

    fn remember_late(
        &self,
        messages: &[PushMessage],
        sent: &[(usize, Outcome)],
        services: &HashMap<String, Service>,
    ) {
        let mut late = lock(&self.late);
        late.pass += 1;
        let pass = late.pass;
        if late.accounts.len() > MOST_LATE {
            late.accounts.clear();
        }
        for (message, (_, outcome)) in messages.iter().zip(sent) {
            // Not those that nobody tried.
            let has_failed =
                || services.values().any(|s| lock(&s.failing).tokens.contains(&message.to));
            if *outcome == Outcome::Accepted {
                late.accounts.remove(&message.user);
            } else if *outcome == Outcome::Unsent && has_failed() {
                late.accounts.insert(message.user.clone(), pass);
            }
        }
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
        if service.is_left_alone(message) || Instant::now() >= end {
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
        service.note(message, outcome);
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
                    place.insert(Service { authorization, failing: Mutex::default() });
                }
            }
            let mut list: Vec<_> = messages.iter().zip(targets).enumerate().collect();
            {
                let late = lock(&self.late);
                let failed = |user| late.accounts.get(user).copied().unwrap_or(0);
                list.sort_by_key(|(_, (message, _))| failed(&message.user));
            }
            let mut work = Vec::with_capacity(list.len());
            for (at, (message, target)) in list {
                let sending = self.send_one(message, target, &signed, end);
                work.push(async move { (at, sending.await) });
            }
            let mut sent: Vec<(usize, Outcome)> =
                stream::iter(work).buffer_unordered(AT_ONCE).collect().await;
            sent.sort_by_key(|(at, _)| *at);
            self.remember_late(messages, &sent, &signed);
            Ok(sent.into_iter().map(|(_, outcome)| outcome).collect())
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
                user: "one".into(),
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
        let of = |user: usize| PushMessage { user: user.to_string(), ..browser.message(503) };
        let list: Vec<PushMessage> = (0..500).map(of).collect();
        let outcomes = sender(&url).send(&list).await.unwrap();
        assert!(outcomes.iter().all(|o| *o == Outcome::Unsent));
        assert!(received.lock().unwrap().len() < 40);
        // Nothing answers at all.
        let outcomes = sender("http://127.0.0.1:1").send(&list[..20]).await.unwrap();
        assert!(outcomes.iter().all(|o| *o == Outcome::Unsent));
    }

    /// Ten subscriptions of one account always fail, and it follows many things.
    #[tokio::test]
    async fn one_account_does_not_hold_back_the_others() {
        let (url, received) = fake().await;
        let bad: Vec<Browser> = (0..10).map(|_| Browser::new()).collect();
        let good = Browser::new();
        let mut list: Vec<PushMessage> = (0..300).map(|n| bad[n % 10].message(429)).collect();
        list.extend((0..5).map(|n| PushMessage { user: format!("other{n}"), ..good.message(201) }));
        let outcomes = sender(&url).send(&list).await.unwrap();
        assert!(outcomes[..300].iter().all(|o| *o == Outcome::Unsent));
        assert_eq!(outcomes[300..], [Outcome::Accepted; 5]);
        assert!(received.lock().unwrap().len() < 50, "each bad one is tried once or so");
    }

    /// Enough accounts to look like a service that is down: the others go first next time.
    #[tokio::test]
    async fn those_that_failed_wait_behind_the_others() {
        let (url, _) = fake().await;
        let bad: Vec<Browser> = (0..40).map(|_| Browser::new()).collect();
        let good = Browser::new();
        let mut list: Vec<PushMessage> = (0..200)
            .map(|n| PushMessage { user: format!("bad{}", n % 40), ..bad[n % 40].message(429) })
            .collect();
        list.push(PushMessage { user: "good".into(), ..good.message(201) });
        let sender = sender(&url);
        assert_eq!(sender.send(&list).await.unwrap()[200], Outcome::Unsent);
        // Those that nobody tried yet are not known: each pass finds some more.
        let mut passes = 1;
        while sender.send(&list).await.unwrap()[200] != Outcome::Accepted {
            passes += 1;
            assert!(passes < 8);
        }
    }
}
