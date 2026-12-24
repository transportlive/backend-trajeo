//! Registration, sessions and changes of an account.

use std::time::Duration;

use serde_json::{Value, json};

use super::credentials::{REFRESH_SECONDS, hash_password, token_hash, verify_password};
use super::dto::{Credentials, Registration, UserPatch, check_password, clean_email, clean_name};
pub use super::export::export;
use super::model::{Rotation, User};
use super::response::{self, UserView};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::config::MINIMUM_AGE;
use crate::core::database::StoreError;
use crate::core::http::extract::{Client, DeviceId};
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::Rule;
use crate::core::random::{random_id, random_token};
use crate::core::time::{age_on, local_day, parse_iso_date};
use crate::modules::photos::service::delete_files;

async fn hash(app: &App, password: String) -> ApiResult<String> {
    app.password_slots.run(move || hash_password(&password)).await?.map_err(ApiError::internal)
}

async fn verify(app: &App, password: String, hash: Option<String>) -> ApiResult<bool> {
    Ok(app.password_slots.run(move || verify_password(&password, hash.as_deref())).await?)
}

/// Asks a signed-in user for the password again: a stolen access token must not
/// be enough to take or erase the account.
async fn confirm(app: &App, user: &User, password: Option<String>) -> ApiResult<()> {
    // Not 401: the access token is fine, renewing it would not help.
    let refused = || ApiError::denied("invalid_credentials", "wrong current password");
    let password = password.filter(|p| !p.is_empty() && p.len() <= 512).ok_or_else(refused)?;
    app.limiter.check(Rule::Password, &user.id).map_err(ApiError::rate_limited)?;
    if !verify(app, password, Some(user.password.clone())).await? {
        return Err(refused());
    }
    app.limiter.refund(Rule::Password, &user.id);
    Ok(())
}

fn session(app: &App, user: &User, id: &str, refresh: &str) -> ApiResult<Value> {
    let access = app.tokens.access(&user.id, id, real_now()).map_err(ApiError::internal)?;
    Ok(response::session(user, &access, refresh))
}

async fn open_session(app: &App, user: &User) -> ApiResult<Value> {
    let (refresh, session_id) = (random_token(), random_id());
    let (hash, id, family) = (token_hash(&refresh), user.id.clone(), session_id.clone());
    let now = real_now();
    app.store(move |s| s.add_refresh_token(&hash, &id, &family, now + REFRESH_SECONDS, now))
        .await?;
    session(app, user, &session_id, &refresh)
}

fn device_hash(app: &App, user: &User, device: &str) -> [u8; 16] {
    app.tokens.pseudonym(&["known", &user.id, device])
}

/// This device will still be let in while others guess the password.
async fn remember_device(app: &App, user: &User, device: DeviceId) -> ApiResult<()> {
    let Some(device) = device.0 else { return Ok(()) };
    let (hash, id) = (device_hash(app, user, &device), user.id.clone());
    Ok(app.store(move |s| s.remember_device(&id, &hash, local_day(real_now()))).await?)
}

fn email_taken(app: &App, client: &Client) -> ApiError {
    // Says that someone has an account: the number of such answers is limited.
    client.charge(app, Rule::TakenEmail, 1.0);
    ApiError::conflict("email_taken", "an account already uses this email")
}

fn check_email_probes(app: &App, client: &Client) -> ApiResult<()> {
    client.ready(app, Rule::TakenEmail)
}

pub async fn register(
    app: &App,
    client: &Client,
    device: DeviceId,
    body: Registration,
) -> ApiResult<Value> {
    client.check(app, Rule::Credentials)?;
    check_email_probes(app, client)?;
    let email = clean_email(&body.email).ok_or_else(|| ApiError::bad_request("invalid email"))?;
    let display_name = clean_name(&body.display_name)?;
    check_password(&body.password, &email)?;
    if body.terms_version != app.config.terms_version {
        return Err(ApiError::invalid("terms_required", "the current terms must be accepted"));
    }
    let now = real_now();
    // The birth date is compared, then dropped: it is never stored nor logged.
    let age = parse_iso_date(&body.birth_date)
        .map(|birth| age_on(birth, local_day(now)))
        .filter(|age| (0..=120).contains(age))
        .ok_or_else(|| ApiError::bad_request("invalid birthDate"))?;
    if age < MINIMUM_AGE {
        return Err(ApiError::denied("underage", "an account cannot be created"));
    }
    let user = User {
        id: random_id(),
        email,
        password: hash(app, body.password).await?,
        display_name,
        moderator: false,
        created_at: now,
        terms_version: body.terms_version,
        terms_accepted_at: now,
        gamification: true,
        trust: 1.0,
    };
    let row = user.clone();
    match app.store(move |s| s.create_user(&row, (now / 86_400) as i32)).await {
        Ok(()) => {
            remember_device(app, &user, device).await?;
            open_session(app, &user).await
        }
        Err(StoreError::Conflict) => Err(email_taken(app, client)),
        Err(error) => Err(error.into()),
    }
}

/// How long a new device waits while an account is under attack.
const SLOW_DOWN: Duration = Duration::from_secs(3);

/// Guesses are counted per account and site, so that nobody can lock the
/// account of someone else, and per account for those spread over many sites:
/// past a hundred failures a new device waits, but is never refused, or a
/// hundred bad guesses would shut the owner out. A device that already signed in
/// has its own allowance and is not concerned by the guesses of others. Only
/// failures count.
pub async fn login(
    app: &App,
    client: &Client,
    device: DeviceId,
    body: Credentials,
) -> ApiResult<Value> {
    client.check(app, Rule::Credentials)?;
    let email = body.email.trim().to_lowercase();
    if email.len() > 254 || body.password.len() > 512 {
        return Err(ApiError::wrong_credentials());
    }
    let wanted = email.clone();
    let user = app.store(move |s| s.user_by_email(&wanted)).await?;
    let known = match (&user, &device.0) {
        (Some(user), Some(device)) => {
            let (hash, id) = (device_hash(app, user, device), user.id.clone());
            app.store(move |s| s.is_known_device(&id, &hash)).await?.then(|| device.clone())
        }
        _ => None,
    };
    let is_new = known.is_none();
    let (rule, key) = match known {
        Some(device) => (Rule::KnownDevice, format!("{email}|{device}")),
        None => (Rule::Account, format!("{email}|{}", client.site)),
    };
    app.limiter.check(rule, &key).map_err(ApiError::rate_limited)?;
    let is_slowed = is_new && app.limiter.check(Rule::AccountTotal, &email).is_err();
    if is_slowed {
        tokio::time::sleep(SLOW_DOWN).await;
    }
    let hash = user.as_ref().map(|u| u.password.clone());
    if !verify(app, body.password, hash).await? {
        return Err(ApiError::wrong_credentials());
    }
    client.charge(app, Rule::Credentials, -1.0);
    app.limiter.refund(rule, &key);
    if is_new && !is_slowed {
        app.limiter.refund(Rule::AccountTotal, &email);
    }
    let user = user.ok_or_else(ApiError::wrong_credentials)?;
    remember_device(app, &user, device).await?;
    open_session(app, &user).await
}

pub async fn refresh(app: &App, client: &Client, token: &str) -> ApiResult<Value> {
    client.check(app, Rule::Refresh)?;
    let old = token_hash(token);
    let next = random_token();
    let new = token_hash(&next);
    let now = real_now();
    let found = app
        .store(move |s| match s.rotate_refresh_token(&old, &new, now + REFRESH_SECONDS, now)? {
            Rotation::Done { user_id, session } => {
                Ok(s.user(&user_id)?.map(|user| (user, session)))
            }
            Rotation::Reused => {
                tracing::warn!("a refresh token was used twice: session revoked");
                Ok(None)
            }
            Rotation::Unknown => Ok(None),
        })
        .await?;
    let (user, id) = found.ok_or_else(ApiError::unauthorized)?;
    session(app, &user, &id, &next)
}

pub async fn logout(app: &App, client: &Client, token: &str) -> ApiResult<()> {
    client.check(app, Rule::Refresh)?;
    let hash = token_hash(token);
    Ok(app.store(move |s| s.revoke_session(&hash)).await?)
}

pub async fn update(
    app: &App,
    client: &Client,
    mut user: User,
    body: UserPatch,
) -> ApiResult<Value> {
    if let Some(name) = &body.display_name {
        user.display_name = clean_name(name)?;
    }
    user.gamification = body.gamification.unwrap_or(user.gamification);
    let email = match &body.email {
        Some(text) => {
            let email = clean_email(text).ok_or_else(|| ApiError::bad_request("invalid email"))?;
            (email != user.email).then_some(email)
        }
        None => None,
    };
    if let Some(password) = &body.new_password {
        check_password(password, email.as_deref().unwrap_or(&user.email))?;
    }
    if email.is_some() || body.new_password.is_some() {
        confirm(app, &user, body.current_password).await?;
    }
    if let Some(email) = email {
        check_email_probes(app, client)?;
        let (id, new) = (user.id.clone(), email.clone());
        match app.store(move |s| s.set_email(&id, &new)).await {
            Ok(()) => user.email = email,
            Err(StoreError::Conflict) => return Err(email_taken(app, client)),
            Err(error) => return Err(error.into()),
        }
    }
    let new_hash = match body.new_password {
        Some(password) => Some(hash(app, password).await?),
        None => None,
    };
    let changed = new_hash.is_some();
    let row = user.clone();
    app.store(move |s| {
        s.update_user(&row.id, &row.display_name, row.gamification)?;
        // Ends every session at once, access tokens included.
        new_hash.map_or(Ok(()), |hash| s.set_password(&row.id, &hash))
    })
    .await?;
    let mut answer = json!(UserView::from(&user));
    if changed {
        // The one who knew the password stays signed in, with new tokens.
        answer["session"] = open_session(app, &user).await?;
    }
    Ok(answer)
}

pub async fn delete(app: &App, user: User, password: Option<String>) -> ApiResult<()> {
    confirm(app, &user, password).await?;
    let photos = app
        .store(move |s| {
            let photos = s.delete_user(&user.id)?;
            s.compact()?;
            Ok(photos)
        })
        .await?;
    delete_files(app, photos).await.map_err(ApiError::internal)
}
