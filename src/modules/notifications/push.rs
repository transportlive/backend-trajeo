//! Sending push notifications. The Expo implementation is optional; by default
//! the server only logs that a message would have been sent.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use anyhow::Result;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::web::sender::WebSender;
use super::web::subscription::is_web;
use crate::core::config::{Config, Secret};

#[derive(Clone, Serialize, PartialEq)]
pub struct PushMessage {
    /// Account of the person. Never sent.
    #[serde(skip)]
    pub user: String,
    pub to: String,
    pub title: String,
    pub body: String,
    pub data: serde_json::Value,
    /// Seconds during which it is still of use to a phone that is off.
    pub ttl: u32,
}

impl std::fmt::Debug for PushMessage {
    /// The token stays out of the logs.
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("PushMessage").field("title", &self.title).finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Accepted,
    /// The app was removed, or the token is not one of ours: forget it.
    DeadToken,
    /// Refused for good.
    Failed,
    /// Did not leave: to be tried again later.
    Unsent,
}

pub type SendFuture<'a> = Pin<Box<dyn Future<Output = Result<Vec<Outcome>>> + Send + 'a>>;

pub trait PushSender: Send + Sync {
    /// One outcome per message, in order.
    fn send<'a>(&'a self, messages: &'a [PushMessage]) -> SendFuture<'a>;

    /// Public key that a browser needs to subscribe. `None`: browsers get nothing.
    fn web_key(&self) -> Option<&str> {
        None
    }
}

/// The phones go one way and the browsers another.
pub struct AllSenders {
    pub phones: Box<dyn PushSender>,
    pub browsers: Option<WebSender>,
}

impl PushSender for AllSenders {
    fn send<'a>(&'a self, messages: &'a [PushMessage]) -> SendFuture<'a> {
        Box::pin(async move {
            let (web, phones): (Vec<usize>, Vec<usize>) =
                (0..messages.len()).partition(|&i| is_web(&messages[i].to));
            let mut outcomes = vec![Outcome::Failed; messages.len()];
            let browsers = self.browsers.as_ref().map(|b| b as &dyn PushSender);
            for (own, sender) in [(phones, Some(&*self.phones)), (web, browsers)] {
                let Some(sender) = sender.filter(|_| !own.is_empty()) else { continue };
                let list: Vec<PushMessage> = own.iter().map(|&i| messages[i].clone()).collect();
                let sent = match sender.send(&list).await {
                    Ok(sent) => sent,
                    // The others keep what was sent to them.
                    Err(error) => {
                        warn!(%error, "push service not usable");
                        vec![Outcome::Unsent; own.len()]
                    }
                };
                own.into_iter().zip(sent).for_each(|(i, outcome)| outcomes[i] = outcome);
            }
            Ok(outcomes)
        })
    }

    fn web_key(&self) -> Option<&str> {
        self.browsers.as_ref()?.web_key()
    }
}

pub struct LogSender;

impl PushSender for LogSender {
    fn send<'a>(&'a self, messages: &'a [PushMessage]) -> SendFuture<'a> {
        // Neither the token nor the text: both say something about a person.
        info!(count = messages.len(), "push notifications not sent (PUSH_MODE=log)");
        Box::pin(async { Ok(vec![Outcome::Accepted; messages.len()]) })
    }
}

/// Expo accepts 100 messages per request.
const BATCH: usize = 100;
/// Additional requests per pass, spent on finding tokens that spoil a batch.
/// What is left over is tried again in the next pass.
const EXTRA_REQUESTS: usize = 60;
/// The service is down when this many requests in a row fail.
const MAX_FAILURES: usize = 3;

pub struct ExpoSender {
    client: reqwest::Client,
    url: String,
    /// Without it, anyone who knows a token can send to it.
    access_token: Secret,
    /// `@owner/project`.
    project: Option<String>,
}

impl ExpoSender {
    pub fn new(client: reqwest::Client, config: &Config) -> Self {
        Self {
            client,
            url: config.push_url.clone(),
            access_token: config.expo_access_token.clone(),
            project: config.expo_project.clone(),
        }
    }
}

#[derive(Deserialize)]
struct Tickets {
    data: Vec<Ticket>,
}

#[derive(Deserialize)]
struct Ticket {
    status: String,
    #[serde(default)]
    details: Details,
}

#[derive(Deserialize, Default)]
struct Details {
    error: Option<String>,
}

#[derive(Deserialize)]
struct Refusal {
    errors: Vec<RequestError>,
}

#[derive(Deserialize)]
struct RequestError {
    code: String,
    /// For mixed projects: the tokens of each project.
    #[serde(default)]
    details: serde_json::Value,
}

enum Reply {
    Outcomes(Vec<Outcome>),
    /// Tokens of several projects, with the project of each token.
    Mixed(HashMap<String, String>),
    /// This group will never be accepted as it is.
    Refused,
    Down(String),
}

impl ExpoSender {
    async fn post(&self, messages: &[&PushMessage]) -> Reply {
        let mut request =
            self.client.post(&self.url).timeout(Duration::from_secs(15)).json(messages);
        if !self.access_token.0.is_empty() {
            request = request.bearer_auth(&self.access_token.0);
        }
        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => return Reply::Down(error.without_url().to_string()),
        };
        let status = response.status();
        if status.is_success() {
            return match response.json::<Tickets>().await {
                Ok(tickets) if tickets.data.len() == messages.len() => {
                    Reply::Outcomes(tickets.data.iter().map(outcome).collect())
                }
                // Probably sent: repeating it would be worse than losing it.
                _ => Reply::Outcomes(vec![Outcome::Failed; messages.len()]),
            };
        }
        if status != StatusCode::BAD_REQUEST && status != StatusCode::PAYLOAD_TOO_LARGE {
            // Also 401 and 403: our own token is wrong, theirs are not.
            return Reply::Down(format!("status {status}"));
        }
        let refusal = response.json::<Refusal>().await.ok();
        let mixed = refusal.into_iter().flat_map(|r| r.errors);
        match mixed.into_iter().find(|e| e.code == "PUSH_TOO_MANY_EXPERIENCE_IDS") {
            Some(error) => Reply::Mixed(projects(&error.details)),
            None => Reply::Refused,
        }
    }
}

fn outcome(ticket: &Ticket) -> Outcome {
    match ticket.details.error.as_deref() {
        _ if ticket.status == "ok" => Outcome::Accepted,
        Some("DeviceNotRegistered") => Outcome::DeadToken,
        _ => Outcome::Failed,
    }
}

/// Turns `{project: [tokens]}` around.
fn projects(details: &serde_json::Value) -> HashMap<String, String> {
    let groups = details.as_object().into_iter().flatten();
    let pairs = groups.flat_map(|(project, tokens)| {
        let tokens = tokens.as_array().into_iter().flatten();
        tokens.filter_map(move |t| Some((t.as_str()?.to_owned(), project.clone())))
    });
    pairs.collect()
}

impl PushSender for ExpoSender {
    /// One bad token must never cost the others their message: a refused group
    /// is split until the culprit is alone.
    fn send<'a>(&'a self, messages: &'a [PushMessage]) -> SendFuture<'a> {
        Box::pin(async move {
            let mut outcomes = vec![Outcome::Unsent; messages.len()];
            let all: Vec<usize> = (0..messages.len()).collect();
            let mut groups: VecDeque<Vec<usize>> = all.chunks(BATCH).map(<[_]>::to_vec).collect();
            let mut requests = groups.len() + EXTRA_REQUESTS;
            let mut failures = 0;
            let mut alone = Vec::new();
            while let Some(group) = groups.pop_front() {
                if requests == 0 || failures == MAX_FAILURES {
                    break;
                }
                requests -= 1;
                let batch: Vec<&PushMessage> = group.iter().map(|&i| &messages[i]).collect();
                let reply = self.post(&batch).await;
                failures = if matches!(reply, Reply::Down(_)) { failures + 1 } else { 0 };
                match reply {
                    Reply::Outcomes(list) => {
                        for (&i, outcome) in group.iter().zip(list) {
                            outcomes[i] = outcome;
                        }
                    }
                    Reply::Down(reason) => warn!(reason, "push service not reached"),
                    Reply::Mixed(projects) => {
                        let mut parts: HashMap<Option<&String>, Vec<usize>> = HashMap::new();
                        for &i in &group {
                            let project = projects.get(&messages[i].to);
                            if self.project.is_some()
                                && project.is_some()
                                && project != self.project.as_ref()
                            {
                                outcomes[i] = Outcome::DeadToken;
                            } else {
                                parts.entry(project).or_default().push(i);
                            }
                        }
                        let kept: usize = parts.values().map(Vec::len).sum();
                        if parts.len() > 1 || kept < group.len() {
                            groups.extend(parts.into_values());
                        } else {
                            split(group, &mut groups, &mut alone);
                        }
                    }
                    Reply::Refused => split(group, &mut groups, &mut alone),
                }
            }
            // Only a service that accepts something can blame a single token.
            let works = outcomes.contains(&Outcome::Accepted);
            for i in alone {
                outcomes[i] = if works { Outcome::DeadToken } else { Outcome::Failed };
            }
            Ok(outcomes)
        })
    }
}

fn split(mut group: Vec<usize>, groups: &mut VecDeque<Vec<usize>>, alone: &mut Vec<usize>) {
    if group.len() < 2 {
        alone.extend(group);
        return;
    }
    let half = group.split_off(group.len() / 2);
    groups.extend([group, half]);
}

/// `ExponentPushToken[...]` or `ExpoPushToken[...]`.
pub fn is_expo_token(token: &str) -> bool {
    let inner = token
        .strip_prefix("ExponentPushToken[")
        .or_else(|| token.strip_prefix("ExpoPushToken["))
        .and_then(|t| t.strip_suffix(']'));
    inner.is_some_and(|t| {
        (10..=200).contains(&t.len())
            && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b))
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::Json;
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    use axum::routing::post;
    use serde_json::{Value, json};

    use super::*;

    /// Follows the documented rules of the real service, which tests never call:
    /// one project per request, and tokens that say `poison` are refused.
    async fn fake(details: bool, down: bool) -> (String, Arc<Mutex<Vec<String>>>) {
        let received = Arc::new(Mutex::new(Vec::new()));
        let inbox = received.clone();
        let answer = move |headers: HeaderMap, Json(batch): Json<Vec<Value>>| async move {
            assert_eq!(headers["authorization"], "Bearer push-access");
            if down {
                return axum::http::StatusCode::BAD_GATEWAY.into_response();
            }
            let tokens: Vec<String> =
                batch.iter().map(|m| m["to"].as_str().unwrap().to_owned()).collect();
            let foreign = |t: &&String| t.contains("foreign");
            let refuse = |errors: Value| {
                (axum::http::StatusCode::BAD_REQUEST, Json(json!({"errors": [errors]})))
                    .into_response()
            };
            if tokens.iter().any(|t| t.contains("poison")) {
                return refuse(json!({"code": "VALIDATION_ERROR"}));
            }
            let others: Vec<&String> = tokens.iter().filter(foreign).collect();
            if !others.is_empty() && others.len() < tokens.len() {
                let ours: Vec<&String> = tokens.iter().filter(|t| !foreign(t)).collect();
                let groups = json!({"@us/app": ours, "@other/app": others});
                let details = if details { groups } else { Value::Null };
                return refuse(json!({"code": "PUSH_TOO_MANY_EXPERIENCE_IDS", "details": details}));
            }
            let data: Vec<Value> = tokens.iter().map(|_| json!({"status": "ok"})).collect();
            inbox.lock().unwrap().extend(tokens);
            Json(json!({"data": data})).into_response()
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let router = axum::Router::new().route("/", post(answer));
        tokio::spawn(async move { axum::serve(listener, router).await });
        (url, received)
    }

    fn sender(url: &str, project: Option<&str>) -> ExpoSender {
        ExpoSender {
            client: reqwest::Client::new(),
            url: url.into(),
            access_token: Secret("push-access".into()),
            project: project.map(Into::into),
        }
    }

    fn messages(count: usize, special: &[(usize, &str)]) -> Vec<PushMessage> {
        let mut list: Vec<PushMessage> = (0..count)
            .map(|i| PushMessage {
                user: String::new(),
                to: format!("token-{i}"),
                title: String::new(),
                body: String::new(),
                data: Value::Null,
                ttl: 60,
            })
            .collect();
        for (i, name) in special {
            list[*i].to = format!("{name}-{i}");
        }
        list
    }

    #[tokio::test]
    async fn a_foreign_token_does_not_stop_the_others() {
        for (details, project) in [(true, Some("@us/app")), (true, None), (false, Some("@us/app"))]
        {
            let (url, received) = fake(details, false).await;
            let list = messages(250, &[(7, "foreign"), (130, "poison")]);
            let outcomes = sender(&url, project).send(&list).await.unwrap();
            let accepted = outcomes.iter().filter(|o| **o == Outcome::Accepted).count();
            assert!(accepted >= 248, "{accepted} accepted");
            assert_eq!(outcomes[130], Outcome::DeadToken);
            if details && project.is_some() {
                assert_eq!(outcomes[7], Outcome::DeadToken);
            }
            let received = received.lock().unwrap();
            assert!(
                (0..250).filter(|i| ![7, 130].contains(i)).all(|i| {
                    received.iter().filter(|t| **t == format!("token-{i}")).count() == 1
                })
            );
        }
    }

    #[tokio::test]
    async fn nothing_is_lost_nor_blamed_when_the_service_is_down() {
        let (url, _) = fake(true, true).await;
        let outcomes = sender(&url, None).send(&messages(700, &[])).await.unwrap();
        assert!(outcomes.iter().all(|o| *o == Outcome::Unsent));
        // Refused alone, and nothing else works: the token is not to blame.
        let (url, _) = fake(true, false).await;
        let only = messages(1, &[(0, "poison")]);
        assert_eq!(sender(&url, None).send(&only).await.unwrap(), [Outcome::Failed]);
    }
}
