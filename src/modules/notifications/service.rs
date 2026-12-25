//! Phones and browsers of a user, and the way of a message to them.

use std::collections::HashMap;
use std::sync::Arc;

use tracing::warn;

use super::dto::WEB;
use super::model::{Delivery, Device, Letter};
use super::push::{Outcome, PushMessage};
use crate::app::App;
use crate::core::database::Database;
use crate::core::http::{ApiError, ApiResult};
use crate::modules::accounts::extract::AuthSession;

pub async fn add_device(app: &App, asked: AuthSession, device: Device) -> ApiResult<()> {
    if device.platform == WEB && app.push.web_key().is_none() {
        return Err(ApiError::disabled("notifications in a browser"));
    }
    let added = app.store(move |s| s.put_device(&asked.user.id, &asked.session, &device)).await?;
    if added { Ok(()) } else { Err(ApiError::quota("at most 10 devices")) }
}

pub async fn delete_device(app: &App, user_id: String, push_token: String) -> ApiResult<()> {
    app.store(move |s| s.delete_device(Some(&user_id), &push_token)).await?;
    Ok(())
}

/// Every message to a person goes through here: another way, such as e-mail, is added
/// here and nowhere else. One answer for each letter, in order. Devices that do not
/// exist any more are forgotten.
pub async fn deliver(app: &Arc<App>, letters: Vec<Letter>) -> anyhow::Result<Vec<Delivery>> {
    let write = move |store: &Database| {
        let (mut messages, mut ranges) = (Vec::new(), Vec::new());
        let mut devices: HashMap<String, Vec<Device>> = HashMap::new();
        for letter in letters {
            if !devices.contains_key(&letter.user_id) {
                devices.insert(letter.user_id.clone(), store.devices(&letter.user_id)?);
            }
            let before = messages.len();
            messages.extend(devices[&letter.user_id].iter().map(|device| PushMessage {
                user: letter.user_id.clone(),
                to: device.push_token.clone(),
                title: letter.title.clone(),
                body: letter.body.clone(),
                data: letter.data.clone(),
                ttl: letter.life,
            }));
            ranges.push(before..messages.len());
        }
        Ok((messages, ranges))
    };
    let (messages, ranges) = app.store(write).await?;
    if messages.is_empty() {
        return Ok(vec![Delivery::Done; ranges.len()]);
    }
    let outcomes = match app.push.send(&messages).await {
        Ok(outcomes) => outcomes,
        Err(error) => {
            warn!(%error, "push service not usable");
            vec![Outcome::Unsent; messages.len()]
        }
    };
    let failed = outcomes.iter().filter(|o| **o == Outcome::Failed).count();
    if failed > 0 {
        warn!(failed, "push notifications refused");
    }
    // Unless one of their devices received it: nobody gets a message twice.
    let delivery = |own: &[Outcome]| {
        let is_unsent = own.contains(&Outcome::Unsent) && !own.contains(&Outcome::Accepted);
        if is_unsent { Delivery::Unsent } else { Delivery::Done }
    };
    let deliveries = ranges.into_iter().map(|range| delivery(&outcomes[range])).collect();
    let sent = messages.into_iter().zip(outcomes);
    let dead: Vec<String> =
        sent.filter(|(_, o)| *o == Outcome::DeadToken).map(|(m, _)| m.to).collect();
    let forget = move |store: &Database| {
        dead.iter().try_for_each(|token| store.delete_device(None, token).map(|_| ()))
    };
    app.store(forget).await?;
    Ok(deliveries)
}
