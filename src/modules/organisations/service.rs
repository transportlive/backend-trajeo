//! Receives the requests of administrations, and lets the admins answer.

use super::dto::{Decision, Form, Refusals};
use super::model::{ACCOUNT_AGE, Asked, Decided, Request, Sent, State};
use super::response::RequestView;
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::{Database, Result as StoreResult};
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::Rule;
use crate::core::time::{local_day, local_hour};
use crate::modules::accounts::model::{Act, User};
use crate::modules::accounts::service::confirm;

pub async fn own(app: &App, user: User) -> ApiResult<Option<Request>> {
    Ok(app.store(move |s| s.administration_request(&user.id)).await?)
}

/// `None` when the account is old enough to ask.
pub fn open_from(user: &User) -> Option<i64> {
    let from = user.created_at + ACCOUNT_AGE;
    (from > real_now()).then_some(from)
}

pub async fn ask(app: &App, client: &Client, user: User, form: Form) -> ApiResult<Option<Request>> {
    let draft = form.check()?;
    if open_from(&user).is_some() {
        return Err(ApiError::denied("account_too_new", "the account must be three days old"));
    }
    // The answer goes there, and an admin decides about whoever holds it.
    if app.post.is_on() && user.verified_at.is_none() {
        return Err(ApiError::denied("email_unverified", "confirm the address first"));
    }
    app.limiter.check(Rule::AdministrationRequest, &user.id).map_err(ApiError::rate_limited)?;
    client.check(app, Rule::AdministrationRequestNetwork)?;
    let work = move |s: &Database| {
        let sent = s.ask_for_administration(&user.id, &draft, real_now())?;
        Ok((sent, s.administration_request(&user.id)?))
    };
    match app.store(work).await? {
        (Sent::Done, request) => Ok(request),
        (Sent::Refused, _) => {
            Err(ApiError::conflict("request_waiting", "nothing to ask, or an answer is to come"))
        }
        (Sent::Full, _) => Err(ApiError::unavailable("too many requests are waiting")),
    }
}

pub async fn withdraw(app: &App, user: User) -> ApiResult<()> {
    let is_gone = app.store(move |s| s.withdraw_administration_request(&user.id)).await?;
    is_gone.then_some(()).ok_or_else(|| ApiError::not_found("no request is waiting"))
}

/// Part of the list, and how many wait.
pub async fn list(
    app: &App,
    state: Option<State>,
    bounds: (u32, u32),
) -> ApiResult<(Vec<Asked>, u32)> {
    let work = move |s: &Database| {
        Ok((s.administration_requests(state, bounds)?, s.waiting_administration_requests()?))
    };
    Ok(app.store(work).await?)
}

fn not_admin() -> ApiError {
    ApiError::forbidden("admins only")
}

/// Accepting gives a kind: it takes the password, as any other way to give one.
pub async fn decide(
    app: &App,
    client: &Client,
    admin: User,
    id: String,
    body: Decision,
) -> ApiResult<()> {
    let (state, reason) = body.check()?;
    if state == State::Accepted {
        confirm(app, client, &admin, body.current_password).await?;
    }
    let act = Act { at: real_now(), admin: admin.id, reason };
    let request = body.request_id;
    let work = move |s: &Database| s.decide_administration_request(&id, &request, state, &act);
    match app.store(work).await? {
        Decided::Done => Ok(()),
        Decided::Unknown => Err(ApiError::not_found("no request is waiting")),
        Decided::Changed => {
            Err(ApiError::conflict("request_changed", "the person sent another request since"))
        }
        Decided::NotAdmin => Err(not_admin()),
    }
}

/// How many were refused.
pub async fn refuse(app: &App, admin: User, body: Refusals) -> ApiResult<u32> {
    let (requests, reason) = body.check()?;
    let act = Act { at: real_now(), admin: admin.id, reason };
    let work = move |s: &Database| s.refuse_administration_requests(&requests, &act);
    app.store(work).await?.ok_or_else(not_admin)
}

/// From this hour on: nobody answers at night.
const REMINDER_HOUR: u8 = 8;

/// Once a day at most, tells the admins that requests wait.
pub fn remind(store: &Database, now: i64) -> StoreResult<()> {
    if local_hour(now) < REMINDER_HOUR {
        return Ok(());
    }
    match store.waiting_administration_requests()? {
        0 => Ok(()),
        count => store.remind_admins(count, local_day(now), now),
    }
}

pub fn exported(store: &Database, user_id: &str) -> StoreResult<Option<RequestView>> {
    Ok(store.administration_request(user_id)?.map(Into::into))
}
