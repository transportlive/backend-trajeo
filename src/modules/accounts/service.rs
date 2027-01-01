//! Registration, sessions and changes of an account.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::credentials::{REFRESH_SECONDS, hash_password, token_hash, verify_password};
use super::dto::{Credentials, OwnKind, Registration, UserPatch, clean_email, clean_name};
use super::model::{Changes, Kind, Rotation, User};
use super::response::{Session, UpdatedUser, UserView};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::config::MINIMUM_AGE;
use crate::core::database::{Database, StoreError};
use crate::core::http::extract::{Client, DeviceId};
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::limits::rate::Rule;
use crate::core::random::{random_id, random_token};
use crate::core::time::{age_on, local_day, parse_iso_date};

/// For the one that gives a new password by e-mail.
pub use super::dto::check_password;
/// For the modules whose changes are acts of an admin too.
pub use super::repository::{close_everything, may_act, write_log};

/// An address in its usual form, for the other modules.
pub fn clean_address(text: &str) -> Option<String> {
    clean_email(text)
}

pub async fn hash(app: &App, password: String) -> ApiResult<String> {
    let work = move |_: &AtomicBool| hash_password(&password);
    let done = app.password_slots.try_run(PATIENCE, work).await?;
    done.ok_or_else(ApiError::busy)?.map_err(ApiError::internal)
}

async fn verify(app: &App, password: String, hash: Option<String>) -> ApiResult<bool> {
    let work = move |_: &AtomicBool| verify_password(&password, hash.as_deref());
    app.password_slots.try_run(PATIENCE, work).await?.ok_or_else(ApiError::busy)
}

/// Asks a signed-in user for the password again: a stolen access token must not
/// be enough to take or erase the account.
pub async fn confirm(
    app: &App,
    client: &Client,
    user: &User,
    password: Option<String>,
) -> ApiResult<()> {
    // Not 401: the access token is fine, renewing it would not help.
    let refused = || ApiError::denied("invalid_credentials", "wrong current password");
    let password = password.filter(|p| !p.is_empty() && p.len() <= 512).ok_or_else(refused)?;
    // Per site: someone else with a stolen token does not use up the attempts of the
    // owner.
    let key = format!("{}|{}", user.id, client.site);
    app.limiter.check(Rule::Password, &key).map_err(ApiError::rate_limited)?;
    // And from anywhere, for this session: the failure that uses up the count ends it.
    // The owner who signs in again has another one, which a thief cannot use up.
    let total = attempts_key(user);
    app.limiter.check(Rule::PasswordTotal, &total).map_err(ApiError::rate_limited)?;
    if !verify(app, password, Some(user.password.clone())).await? {
        note_refusal(app, user).await?;
        return Err(refused());
    }
    app.limiter.refund(Rule::Password, &key);
    app.limiter.refund(Rule::PasswordTotal, &total);
    Ok(())
}

fn attempts_key(user: &User) -> String {
    format!("{}|{}", user.id, user.session.as_deref().unwrap_or_default())
}

/// The failure that uses up the count also ends its session: it is more likely a stolen
/// one than its owner, who signs in again.
async fn note_refusal(app: &App, user: &User) -> ApiResult<()> {
    let is_last = app.limiter.ready(Rule::PasswordTotal, &attempts_key(user)).is_err();
    if is_last {
        tracing::warn!(account = user.id, "too many wrong passwords in a session: it is ended");
    }
    let ended = user.session.clone().filter(|_| is_last);
    let (id, is_admin) = (user.id.clone(), user.kind == Kind::Admin);
    let work = move |s: &Database| {
        if is_admin {
            s.log_refused_password(&id, real_now())?;
        }
        ended.map_or(Ok(()), |session| s.end_session(&id, &session))
    };
    Ok(app.store(work).await?)
}

fn suspended() -> ApiError {
    ApiError::denied("suspended", "this account is suspended")
}

fn session(app: &App, user: &User, id: &str, refresh: &str) -> ApiResult<Session> {
    let access = app.tokens.access(&user.id, id, real_now()).map_err(ApiError::internal)?;
    Ok(Session::new(user, access, refresh))
}

pub async fn open_session(app: &App, user: &User) -> ApiResult<Session> {
    let (refresh, session_id) = (random_token(), random_id());
    let (hash, id, family) = (token_hash(&refresh), user.id.clone(), session_id.clone());
    let now = real_now();
    let work =
        move |s: &Database| s.add_refresh_token(&hash, &id, &family, now + REFRESH_SECONDS, now);
    if !app.store(work).await? {
        return Err(suspended());
    }
    session(app, user, &session_id, &refresh)
}

fn device_hash(app: &App, user: &User, device: &str) -> [u8; 16] {
    app.tokens.pseudonym(&["known", &user.id, device])
}

/// This device will still be let in while others guess the password.
pub async fn remember_device(app: &App, user: &User, device: DeviceId) -> ApiResult<()> {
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
) -> ApiResult<Session> {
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
        kind: body.kind.into(),
        suspended_at: None,
        created_at: now,
        terms_version: body.terms_version,
        terms_accepted_at: now,
        gamification: true,
        trust: 1.0,
        language: body.language,
        verified_at: None,
        session: None,
    };
    let row = user.clone();
    // Many accounts from one place: they are made, and their owners ask for the link.
    let asks_proof = client.check(app, Rule::MailProof).is_ok();
    match app.store(move |s| s.create_user(&row, local_day(now), asks_proof)).await {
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
) -> ApiResult<Session> {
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
    // Only to who knows the password: a guess learns nothing.
    if user.suspended_at.is_some() {
        return Err(suspended());
    }
    remember_device(app, &user, device).await?;
    open_session(app, &user).await
}

pub async fn refresh(app: &App, client: &Client, token: &str) -> ApiResult<Session> {
    client.check(app, Rule::Refresh)?;
    let old = token_hash(token);
    let next = random_token();
    let new = token_hash(&next);
    let now = real_now();
    let found = app
        .store(move |s| match s.rotate_refresh_token(&old, &new, now + REFRESH_SECONDS, now)? {
            Rotation::Done { user_id, session } => {
                let user = s.user(&user_id)?.filter(|user| user.suspended_at.is_none());
                Ok(user.map(|user| (user, session)))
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
    device: DeviceId,
    user: User,
    body: UserPatch,
) -> ApiResult<UpdatedUser> {
    let display_name = body.display_name.as_deref().map(clean_name).transpose()?;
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
        confirm(app, client, &user, body.current_password).await?;
    }
    if email.is_some() {
        check_email_probes(app, client)?;
        // Each one writes to an address that anybody may have typed.
        client.check(app, Rule::MailProof)?;
        app.limiter.check(Rule::AddressChange, &user.id).map_err(ApiError::rate_limited)?;
    }
    let password = match body.new_password {
        Some(password) => Some(hash(app, password).await?),
        None => None,
    };
    let is_new_password = password.is_some();
    // Only what was asked for: another change can happen meanwhile.
    let changes = Changes {
        email,
        display_name,
        gamification: body.gamification,
        language: body.language,
        password,
    };
    let id = user.id;
    let user = match app.store(move |s| s.update_user(&id, &changes, real_now())).await {
        Ok(user) => user.ok_or_else(ApiError::unauthorized)?,
        Err(StoreError::Conflict) => return Err(email_taken(app, client)),
        Err(error) => return Err(error.into()),
    };
    // The one who knew the password stays signed in, with new tokens.
    let session = if is_new_password {
        remember_device(app, &user, device).await?;
        Some(open_session(app, &user).await?)
    } else {
        None
    };
    Ok(UpdatedUser { user: UserView::from(&user), session })
}

/// A person goes from one to the other of the kinds that need nobody. The boards of
/// a merchant must be deleted first: they would stay without anyone to see them.
pub async fn choose_kind(app: &App, user: User, kind: OwnKind) -> ApiResult<UserView> {
    let (id, kind) = (user.id.clone(), Kind::from(kind));
    let is_changed = app.store(move |s| s.choose_kind(&id, kind)).await?;
    if !is_changed {
        return Err(match user.kind {
            Kind::User | Kind::Merchant => {
                ApiError::conflict("boards_left", "delete the boards of the account first")
            }
            _ => ApiError::forbidden("only an admin changes this kind of account"),
        });
    }
    Ok(UserView::from(&User { kind, ..user }))
}
