//! Creates and revokes tokens, recognises them, and counts what they use.

use std::collections::BTreeSet;
use std::time::Instant;

use sha2::{Digest, Sha256};
use tokio::sync::SemaphorePermit;

use super::model::{ApiToken, DataAccess, HEAVY, LENGTH, PREFIX, SHOWN};
use super::response::{AccessCopy, CreatedToken, Offer, TokenList, TokenView, UsageView};
use super::usage::{Outcome, Quota, Refusal, Standing};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::{Database, Result as StoreResult};
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::random::{random_id, random_token};
use crate::core::time::{local_day, local_time_on};
use crate::modules::accounts::model::User;
use crate::modules::accounts::service::confirm;
use crate::modules::carriers::service::credits;

/// The tokens are random, so a plain hash is enough to store them.
fn secret_hash(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

/// Also for the endpoint that accepts nothing else than these tokens.
pub fn unauthorized() -> ApiError {
    ApiError::unauthorized()
        .saying("a valid API token is required: unknown, expired or revoked, or none was sent")
}

/// Licence and credit, for headers: in ASCII.
pub fn terms(app: &App) -> (String, String) {
    let credits = credits(app);
    let licences: BTreeSet<&str> = credits.iter().map(|(_, credit)| credit.license).collect();
    let texts: Vec<&str> = credits.iter().map(|(_, credit)| credit.text.as_str()).collect();
    let credit = texts.join("; ").replace('\u{2013}', "-");
    let credit: String = credit.chars().filter(|c| matches!(c, ' '..='~')).collect();
    (licences.into_iter().collect::<Vec<_>>().join(", "), format!("{credit} (modified data)"))
}

pub fn offer(app: &App) -> Offer {
    Offer::new(app.config.api_units_per_minute, app.config.api_units_per_day)
}

pub fn check_enabled(app: &App) -> ApiResult<()> {
    let enabled = app.config.api_units_per_day > 0;
    enabled.then_some(()).ok_or_else(|| ApiError::disabled("access with tokens"))
}

pub async fn create(
    app: &App,
    client: &Client,
    user: User,
    (name, days): (String, u32),
    password: Option<String>,
) -> ApiResult<CreatedToken> {
    check_enabled(app)?;
    // A stolen session must not leave a longer access behind.
    confirm(app, client, &user, password).await?;
    let secret = format!("{PREFIX}{}", random_token());
    let now = real_now();
    let token = ApiToken {
        id: random_id(),
        name,
        prefix: secret[..SHOWN].to_owned(),
        created_at: now,
        expires_at: now + i64::from(days) * 86_400,
        last_used: None,
    };
    let (hash, row) = (secret_hash(&secret), token.clone());
    let work = move |s: &Database| {
        let added = s.add_api_token(&user.id, &hash, &row)?;
        Ok((added, s.user(&user.id)?.is_some_and(|user| user.suspended_at.is_none())))
    };
    let (added, is_open) = app.store(work).await?;
    if !is_open {
        return Err(ApiError::unauthorized());
    }
    if !added {
        return Err(ApiError::quota("at most 5 active tokens: revoke one first"));
    }
    Ok(CreatedToken { view: TokenView::new(token, now), token: secret })
}

pub async fn list(app: &App, user: User) -> ApiResult<TokenList> {
    check_enabled(app)?;
    let (now, id) = (real_now(), user.id.clone());
    let (tokens, usage) = app.store(move |s| Ok((s.api_tokens(&id)?, s.api_usage(&id)?))).await?;
    let today = local_day(now);
    let saved = usage.filter(|u| u.day == today).map_or(0, |u| u.used);
    Ok(TokenList {
        items: tokens.into_iter().map(|t| TokenView::new(t, now)).collect(),
        usage: UsageView {
            today: standing(app, &user.id).map_or(saved, |s| s.used_today),
            per_day: app.config.api_units_per_day,
            per_minute: app.config.api_units_per_minute,
            resets_at: local_time_on(today + 1, 0),
        },
    })
}

/// At once: every request looks its token up.
pub async fn revoke(app: &App, user: User, id: String) -> ApiResult<()> {
    let deleted = app.store(move |s| s.delete_api_token(&user.id, &id)).await?;
    deleted.then_some(()).ok_or_else(|| ApiError::not_found("no such token"))
}

pub fn exported(store: &Database, user_id: &str) -> StoreResult<AccessCopy> {
    Ok(AccessCopy::new(store.api_tokens(user_id)?, store.api_usage(user_id)?, real_now()))
}

/// Whose token it is. The hash is the key of the search: how long it takes tells
/// nothing about the tokens that exist.
pub async fn recognise(app: &App, secret: &str) -> ApiResult<Option<DataAccess>> {
    let plausible = secret.len() == LENGTH
        && secret.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !plausible {
        return Ok(None);
    }
    let (hash, now) = (secret_hash(secret), real_now());
    let today = local_day(now);
    let work = move |s: &Database| {
        let access = s.api_access(&hash, now)?;
        if let Some(access) = access.as_ref().filter(|a| a.last_used != Some(today)) {
            s.touch_api_token(access, today)?;
        }
        Ok(access)
    };
    Ok(app.store(work).await?)
}

/// Seconds until the count of the day starts again.
pub fn until_midnight() -> u64 {
    let now = real_now();
    (local_time_on(local_day(now) + 1, 0) - now).max(1) as u64
}

fn refused(refusal: Refusal) -> ApiError {
    match refusal {
        Refusal::Minute(seconds) => ApiError::rate_limited(seconds)
            .saying("the allowance of your account for this minute is used up"),
        Refusal::Day => ApiError::rate_limited(until_midnight()).saying(
            "the allowance of your account for today is used up, until midnight in Brussels",
        ),
        Refusal::Everyone(seconds) => {
            ApiError::unavailable("too many requests with API tokens at the moment").after(seconds)
        }
    }
}

/// Takes units from the allowance of the account, or explains the refusal.
pub async fn spend(app: &App, access: &DataAccess, units: u32) -> ApiResult<()> {
    if units == 0 {
        return Ok(());
    }
    let (quota, user) = (Quota::from(&app.config), access.user_id.as_str());
    let today = local_day(real_now());
    let take = || app.api_meter.spend(quota, user, units, today, Instant::now());
    let mut outcome = take();
    while outcome == Outcome::Unknown {
        let id = user.to_owned();
        let known = app.store(move |s| s.api_usage(&id)).await?;
        app.api_meter.open(quota, user, known, today, Instant::now());
        outcome = take();
    }
    match outcome {
        Outcome::Refused(refusal) => return Err(refused(refusal)),
        Outcome::Spent(Some(usage)) => {
            let id = user.to_owned();
            app.store(move |s| s.reserve_api_usage(&id, usage)).await?;
        }
        Outcome::Spent(None) | Outcome::Unknown => {}
    }
    Ok(())
}

/// A place for a costly request; the others get theirs at once. Without one in
/// time, the units are given back.
pub async fn place<'a>(
    app: &'a App,
    access: &DataAccess,
    units: u32,
) -> ApiResult<Option<SemaphorePermit<'a>>> {
    if units < HEAVY {
        return Ok(None);
    }
    if let Ok(Ok(place)) = tokio::time::timeout(PATIENCE, app.api_meter.heavy.acquire()).await {
        return Ok(Some(place));
    }
    app.api_meter.refund(&access.user_id, units);
    Err(ApiError::busy())
}

pub fn standing(app: &App, user_id: &str) -> Option<Standing> {
    let today = local_day(real_now());
    app.api_meter.standing(Quota::from(&app.config), user_id, today, Instant::now())
}

/// Writes the exact counts of the accounts that ask for nothing more, or of all
/// of them when the server stops. Blocking.
pub fn settle(app: &App, store: &Database, all: bool) -> StoreResult<()> {
    store.settle_api_usage(&app.api_meter.close(all, Instant::now()))
}
