use std::sync::Arc;
use std::time::Duration;

use axum::Json as Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::dashboards::{commute_view, zone_view};
use super::error::{ApiError, ApiResult};
use super::extract::{Auth, Client, DeviceId, Json};
use crate::app::App;
use crate::auth::{ACCESS_SECONDS, REFRESH_SECONDS, hash_password, token_hash, verify_password};
use crate::clock::real_now;
use crate::config::MINIMUM_AGE;
use crate::jobs::delete_photo_files;
use crate::passwords::is_common;
use crate::progress;
use crate::push::is_expo_token;
use crate::random::{random_id, random_token};
use crate::ratelimit::Rule;
use crate::store::{
    Device, Favorite, FavoriteKind, Photo, PhotoFilter, PhotoStatus, Rotation, StoreError, User,
};
use crate::time::{age_on, format_day, local_day, parse_iso_date};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    id: String,
    email: String,
    display_name: String,
    role: &'static str,
    created_at: i64,
    terms_version: String,
    gamification: bool,
}

impl From<&User> for UserView {
    fn from(user: &User) -> Self {
        Self {
            id: user.id.clone(),
            email: user.email.clone(),
            display_name: user.display_name.clone(),
            role: if user.moderator { "moderator" } else { "user" },
            created_at: user.created_at,
            terms_version: user.terms_version.clone(),
            gamification: user.gamification,
        }
    }
}

fn clean_email(text: &str) -> Option<String> {
    let email = text.trim().to_lowercase();
    let (local, domain) = email.split_once('@')?;
    let valid = email.len() <= 254
        && !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && !email.chars().any(|c| c.is_whitespace() || c.is_control());
    valid.then_some(email)
}

fn clean_name(text: &str) -> ApiResult<String> {
    let name = text.trim();
    let length = name.chars().count();
    if (2..=30).contains(&length) && !name.chars().any(char::is_control) {
        Ok(name.to_owned())
    } else {
        Err(ApiError::bad_request("displayName must have 2 to 30 characters"))
    }
}

/// Length is what counts (NIST SP 800-63B); the upper bound limits the work.
fn check_password(password: &str, email: &str) -> ApiResult<()> {
    let length = password.chars().count();
    let repeated = password.chars().all(|c| password.starts_with(c));
    let lower = password.to_lowercase();
    let own_name = email.split('@').any(|part| part == lower) || lower == email;
    if !(10..=128).contains(&length) || repeated || own_name || is_common(password) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "weak_password",
            "the password must have 10 to 128 characters and not be a common one",
        ));
    }
    Ok(())
}

async fn hash(app: &App, password: String) -> ApiResult<String> {
    app.password_slots.run(move || hash_password(&password)).await?.map_err(ApiError::internal)
}

async fn verify(app: &App, password: String, hash: Option<String>) -> ApiResult<bool> {
    Ok(app.password_slots.run(move || verify_password(&password, hash.as_deref())).await?)
}

/// Asks a signed-in user for the password again: a stolen access token must not
/// be enough to take or erase the account.
async fn confirm(app: &App, user: &User, password: Option<String>) -> ApiResult<()> {
    let refused = || {
        // Not 401: the access token is fine, renewing it would not help.
        ApiError::new(StatusCode::FORBIDDEN, "invalid_credentials", "wrong current password")
    };
    let password = password.filter(|p| !p.is_empty() && p.len() <= 512).ok_or_else(refused)?;
    app.limiter.check(Rule::Password, &user.id).map_err(ApiError::rate_limited)?;
    if !verify(app, password, Some(user.password.clone())).await? {
        return Err(refused());
    }
    app.limiter.refund(Rule::Password, &user.id);
    Ok(())
}

fn session(app: &App, user: &User, id: &str, refresh: &str) -> ApiResult<Value> {
    Ok(json!({
        "accessToken": app.tokens.access(&user.id, id, real_now()).map_err(ApiError::internal)?,
        "refreshToken": refresh,
        "expiresIn": ACCESS_SECONDS,
        "user": UserView::from(user),
    }))
}

async fn open_session(app: &Arc<App>, user: &User) -> ApiResult<Value> {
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
async fn remember_device(app: &Arc<App>, user: &User, device: DeviceId) -> ApiResult<()> {
    let Some(device) = device.0 else { return Ok(()) };
    let (hash, id) = (device_hash(app, user, &device), user.id.clone());
    Ok(app.store(move |s| s.remember_device(&id, &hash, local_day(real_now()))).await?)
}

fn email_taken(app: &App, client: &Client) -> ApiError {
    // Says that someone has an account: the number of such answers is limited.
    client.charge(app, Rule::TakenEmail, 1.0);
    ApiError::new(StatusCode::CONFLICT, "email_taken", "an account already uses this email")
}

fn check_email_probes(app: &App, client: &Client) -> ApiResult<()> {
    client.ready(app, Rule::TakenEmail)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Registration {
    email: String,
    password: String,
    display_name: String,
    birth_date: String,
    terms_version: String,
}

pub async fn register(
    State(app): State<Arc<App>>,
    client: Client,
    device: DeviceId,
    Json(body): Json<Registration>,
) -> ApiResult<(StatusCode, Body<Value>)> {
    client.check(&app, Rule::Credentials)?;
    check_email_probes(&app, &client)?;
    let email = clean_email(&body.email).ok_or_else(|| ApiError::bad_request("invalid email"))?;
    let display_name = clean_name(&body.display_name)?;
    check_password(&body.password, &email)?;
    if body.terms_version != app.config.terms_version {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "terms_required",
            "the current terms must be accepted",
        ));
    }
    let now = real_now();
    // The birth date is compared, then dropped: it is never stored nor logged.
    let age = parse_iso_date(&body.birth_date)
        .map(|birth| age_on(birth, local_day(now)))
        .filter(|age| (0..=120).contains(age))
        .ok_or_else(|| ApiError::bad_request("invalid birthDate"))?;
    if age < MINIMUM_AGE {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "underage",
            "an account cannot be created",
        ));
    }
    let user = User {
        id: random_id(),
        email,
        password: hash(&app, body.password).await?,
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
            remember_device(&app, &user, device).await?;
            Ok((StatusCode::CREATED, Body(open_session(&app, &user).await?)))
        }
        Err(StoreError::Conflict) => Err(email_taken(&app, &client)),
        Err(error) => Err(error.into()),
    }
}

#[derive(Deserialize)]
pub struct Credentials {
    email: String,
    password: String,
}

fn invalid_credentials() -> ApiError {
    ApiError::new(StatusCode::UNAUTHORIZED, "invalid_credentials", "wrong email or password")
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
    State(app): State<Arc<App>>,
    client: Client,
    device: DeviceId,
    Json(body): Json<Credentials>,
) -> ApiResult<Body<Value>> {
    client.check(&app, Rule::Credentials)?;
    let email = body.email.trim().to_lowercase();
    if email.len() > 254 || body.password.len() > 512 {
        return Err(invalid_credentials());
    }
    let wanted = email.clone();
    let user = app.store(move |s| s.user_by_email(&wanted)).await?;
    let known = match (&user, &device.0) {
        (Some(user), Some(device)) => {
            let (hash, id) = (device_hash(&app, user, device), user.id.clone());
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
    if !verify(&app, body.password, hash).await? {
        return Err(invalid_credentials());
    }
    client.charge(&app, Rule::Credentials, -1.0);
    app.limiter.refund(rule, &key);
    if is_new && !is_slowed {
        app.limiter.refund(Rule::AccountTotal, &email);
    }
    let user = user.ok_or_else(invalid_credentials)?;
    remember_device(&app, &user, device).await?;
    Ok(Body(open_session(&app, &user).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshBody {
    refresh_token: String,
}

pub async fn refresh(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<RefreshBody>,
) -> ApiResult<Body<Value>> {
    client.check(&app, Rule::Refresh)?;
    let old = token_hash(&body.refresh_token);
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
    Ok(Body(session(&app, &user, &id, &next)?))
}

pub async fn logout(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<RefreshBody>,
) -> ApiResult<StatusCode> {
    client.check(&app, Rule::Refresh)?;
    let hash = token_hash(&body.refresh_token);
    app.store(move |s| s.revoke_session(&hash)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn me(Auth(user): Auth) -> Body<UserView> {
    Body(UserView::from(&user))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserPatch {
    display_name: Option<String>,
    gamification: Option<bool>,
    email: Option<String>,
    current_password: Option<String>,
    new_password: Option<String>,
}

pub async fn update_me(
    State(app): State<Arc<App>>,
    Auth(mut user): Auth,
    client: Client,
    Json(body): Json<UserPatch>,
) -> ApiResult<Body<Value>> {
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
        confirm(&app, &user, body.current_password).await?;
    }
    if let Some(email) = email {
        check_email_probes(&app, &client)?;
        let (id, new) = (user.id.clone(), email.clone());
        match app.store(move |s| s.set_email(&id, &new)).await {
            Ok(()) => user.email = email,
            Err(StoreError::Conflict) => return Err(email_taken(&app, &client)),
            Err(error) => return Err(error.into()),
        }
    }
    let new_hash = match body.new_password {
        Some(password) => Some(hash(&app, password).await?),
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
        answer["session"] = open_session(&app, &user).await?;
    }
    Ok(Body(answer))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deletion {
    current_password: Option<String>,
}

pub async fn delete_me(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<Deletion>,
) -> ApiResult<StatusCode> {
    confirm(&app, &user, body.current_password).await?;
    let photos = app
        .store(move |s| {
            let photos = s.delete_user(&user.id)?;
            s.compact()?;
            Ok(photos)
        })
        .await?;
    delete_photo_files(&app, photos).await.map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notify {
    #[serde(default)]
    alerts: bool,
    delay_minutes: Option<u16>,
    #[serde(default = "every_day")]
    days: Vec<u8>,
    from: Option<String>,
    to: Option<String>,
}

fn every_day() -> Vec<u8> {
    (1..=7).collect()
}

pub fn clock_text(minute: Option<u16>) -> Option<String> {
    minute.map(|m| format!("{:02}:{:02}", m / 60, m % 60))
}

pub fn parse_clock(text: Option<&str>) -> ApiResult<Option<u16>> {
    let parse = |text: &str| -> Option<u16> {
        let (hours, minutes) = text.split_once(':')?;
        let two_digits = |t: &str| t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit());
        if !two_digits(hours) || !two_digits(minutes) {
            return None;
        }
        let (hours, minutes): (u16, u16) = (hours.parse().ok()?, minutes.parse().ok()?);
        (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
    };
    match text {
        None => Ok(None),
        Some(text) => {
            parse(text).map(Some).ok_or_else(|| ApiError::bad_request("times are written HH:MM"))
        }
    }
}

fn favorite_view(favorite: &Favorite) -> Value {
    json!({
        "kind": favorite.kind.as_str(),
        "id": favorite.id,
        "notify": Notify {
            alerts: favorite.alerts,
            delay_minutes: favorite.delay_minutes,
            days: (1..=7).filter(|d| favorite.days >> (d - 1) & 1 == 1).collect(),
            from: clock_text(favorite.from_minute),
            to: clock_text(favorite.to_minute),
        },
        "createdAt": favorite.created_at,
    })
}

pub async fn favorites(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    let list = app.store(move |s| s.favorites(&user.id)).await?;
    Ok(Body(json!({"items": list.iter().map(favorite_view).collect::<Vec<_>>()})))
}

fn parse_kind(kind: &str) -> ApiResult<FavoriteKind> {
    FavoriteKind::parse(kind).ok_or_else(|| ApiError::bad_request("kind must be route or stop"))
}

pub async fn favorite(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path((kind, id)): Path<(String, String)>,
) -> ApiResult<Body<Value>> {
    let kind = parse_kind(&kind)?;
    let list = app.store(move |s| s.favorites(&user.id)).await?;
    let found = list.iter().find(|f| f.kind == kind && f.id == id);
    found.map(|f| Body(favorite_view(f))).ok_or_else(|| ApiError::not_found("not a favourite"))
}

const MAX_FAVORITES: usize = 100;

#[derive(Deserialize)]
pub struct FavoriteBody {
    notify: Option<Notify>,
}

pub async fn put_favorite(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path((kind, id)): Path<(String, String)>,
    Json(body): Json<FavoriteBody>,
) -> ApiResult<Body<Value>> {
    let kind = parse_kind(&kind)?;
    let state = app.state();
    let known = match kind {
        FavoriteKind::Route => state.timetable.find_route(&id),
        FavoriteKind::Stop => state.timetable.find_stop(&id),
    };
    if known.is_none() {
        return Err(ApiError::not_found("unknown route or stop"));
    }
    let notify = body.notify.unwrap_or(Notify {
        alerts: false,
        delay_minutes: None,
        days: every_day(),
        from: None,
        to: None,
    });
    if notify.delay_minutes.is_some_and(|m| !(1..=120).contains(&m)) {
        return Err(ApiError::bad_request("delayMinutes must be between 1 and 120"));
    }
    if notify.days.iter().any(|d| !(1..=7).contains(d)) {
        return Err(ApiError::bad_request("days go from 1 (Monday) to 7"));
    }
    let favorite = Favorite {
        user_id: user.id,
        kind,
        id,
        alerts: notify.alerts,
        delay_minutes: notify.delay_minutes,
        days: notify.days.iter().fold(0, |bits, d| bits | 1 << (d - 1)),
        from_minute: parse_clock(notify.from.as_deref())?,
        to_minute: parse_clock(notify.to.as_deref())?,
        created_at: app.clock.now(),
    };
    let view = app
        .store(move |s| {
            let existing = s.favorites(&favorite.user_id)?;
            let same = existing.iter().find(|f| f.kind == favorite.kind && f.id == favorite.id);
            if same.is_none() && existing.len() >= MAX_FAVORITES {
                return Ok(None);
            }
            let created_at = same.map_or(favorite.created_at, |f| f.created_at);
            let favorite = Favorite { created_at, ..favorite };
            s.put_favorite(&favorite)?;
            Ok(Some(favorite_view(&favorite)))
        })
        .await?;
    view.map(Body).ok_or_else(|| ApiError::bad_request("too many favourites"))
}

pub async fn delete_favorite(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path((kind, id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let kind = parse_kind(&kind)?;
    app.store(move |s| s.delete_favorite(&user.id, kind, &id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceBody {
    push_token: String,
    #[serde(default)]
    platform: Option<String>,
}

pub async fn add_device(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<DeviceBody>,
) -> ApiResult<StatusCode> {
    if !is_expo_token(&body.push_token) {
        return Err(ApiError::bad_request("pushToken is not an Expo push token"));
    }
    let platform = body.platform.unwrap_or_default();
    if platform != "ios" && platform != "android" {
        return Err(ApiError::bad_request("platform must be ios or android"));
    }
    let device = Device { push_token: body.push_token, platform };
    let added = app
        .store(move |s| {
            let devices = s.devices(&user.id)?;
            let known = devices.iter().any(|d| d.push_token == device.push_token);
            if !known && devices.len() >= 10 {
                return Ok(false);
            }
            s.put_device(&user.id, &device)?;
            Ok(true)
        })
        .await?;
    if added { Ok(StatusCode::NO_CONTENT) } else { Err(ApiError::bad_request("too many devices")) }
}

pub async fn delete_device(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<DeviceBody>,
) -> ApiResult<StatusCode> {
    app.store(move |s| s.delete_device(Some(&user.id), &body.push_token)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Every photo of a user, whatever its status.
fn photos_of(store: &dyn crate::store::Store, user_id: &str) -> crate::store::Result<Vec<Photo>> {
    store.photos(&PhotoFilter { user_id: Some(user_id), ..Default::default() }, 0, 10_000)
}

pub async fn progress(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    let (counters, photos) =
        app.store(move |s| Ok((s.progress(&user.id)?, photos_of(s, &user.id)?))).await?;
    let approved: Vec<&Photo> =
        photos.iter().filter(|p| p.status == PhotoStatus::Approved).collect();
    let models: std::collections::HashSet<_> =
        approved.iter().filter_map(|p| p.vehicle_model.as_deref()).collect();
    let (level, next) = progress::level(counters.points);
    Ok(Body(json!({
        "points": counters.points,
        "level": level,
        "nextLevelAt": next,
        "badges": progress::badges(&counters, approved.len(), models.len()),
    })))
}

/// Everything held about the user (GDPR articles 15 and 20).
pub async fn export(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    let id = user.id.clone();
    let (favorites, devices, progress, reports, photos, activity, saved) = app
        .store(move |s| {
            Ok((
                s.favorites(&id)?,
                s.devices(&id)?,
                s.progress(&id)?,
                s.reports_of(&id)?,
                photos_of(s, &id)?,
                s.activity(&id)?,
                (s.zones(&id)?, s.commutes(&id)?, s.dashboard(&id)?),
            ))
        })
        .await?;
    let (zones, commutes, dashboard) = saved;
    let dashboard: Option<Value> = dashboard.and_then(|text| serde_json::from_str(&text).ok());
    let devices: Vec<Value> = devices
        .iter()
        .map(|d| json!({"pushToken": d.push_token, "platform": d.platform}))
        .collect();
    let reports: Vec<Value> = reports
        .iter()
        .map(|r| json!({"tripId": r.trip_id, "serviceDate": format_day(r.day), "level": r.level, "at": r.at}))
        .collect();
    let notifications: Vec<Value> = activity
        .notifications
        .iter()
        .map(|n| json!({"key": n.key, "subject": n.subject, "date": format_day(n.day), "delayMinutes": n.delay}))
        .collect();
    let sessions: Vec<Value> =
        activity.sessions.iter().map(|expires| json!({"expiresAt": expires})).collect();
    let photos: Vec<Value> = photos
        .iter()
        .map(|p| {
            json!({
                "id": p.id, "routeId": p.route_id, "vehicleModel": p.vehicle_model,
                "status": p.status, "reason": p.reason, "createdAt": p.created_at,
                "licenseVersion": p.license_version, "licenseAcceptedAt": p.license_accepted_at,
                "openDataConsent": p.open_data,
            })
        })
        .collect();
    Ok(Body(json!({
        "exportedAt": real_now(),
        "user": UserView::from(&user),
        "termsAcceptedAt": user.terms_accepted_at,
        "reportReliability": user.trust,
        "favorites": favorites.iter().map(favorite_view).collect::<Vec<_>>(),
        "zones": zones.iter().map(zone_view).collect::<Vec<_>>(),
        "commutes": commutes.iter().map(commute_view).collect::<Vec<_>>(),
        "dashboard": dashboard,
        "devices": devices,
        "progress": {
            "points": progress.points, "confirmedReports": progress.confirmed,
            "confirmationsOfOthers": progress.seconded, "confirmedSeatReports": progress.seats,
            "settledReports": progress.reports,
        },
        "pendingReports": reports,
        "photos": photos,
        "lastActiveDate": format_day(activity.last_active),
        "sessions": sessions,
        "notifications": notifications,
        "knownDevices": activity
            .known_devices
            .iter()
            .map(|&d| json!({"lastSignInDate": format_day(d)}))
            .collect::<Vec<_>>(),
        "recentConfirmations":
            activity.confirmations.iter().map(|&d| format_day(d)).collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails() {
        assert_eq!(clean_email(" A@Example.org ").as_deref(), Some("a@example.org"));
        for bad in ["a", "@b.c", "a@b", "a@.c", "a b@c.d", "a@b@c.d", "a@b.c."] {
            assert!(clean_email(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn password_rules() {
        assert!(check_password("a long sentence", "a@b.c").is_ok());
        for bad in ["short", "aaaaaaaaaaaa", "someone@b.org", "password123", &"x1".repeat(100)] {
            assert!(check_password(bad, "someone@b.org").is_err(), "{bad}");
        }
    }

    #[test]
    fn clock_times() {
        assert_eq!(parse_clock(Some("07:30")).unwrap(), Some(450));
        assert_eq!(clock_text(Some(450)).as_deref(), Some("07:30"));
        for bad in ["24:00", "7:30", "07:60", "0730", "+1:00"] {
            assert!(parse_clock(Some(bad)).is_err(), "{bad}");
        }
    }
}
