//! Receives the requests of administrations, and lets the admins answer.

use super::dto::{Decision, Form};
use super::model::{Asked, Request, Sent, State};
use super::response::RequestView;
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::{Database, Result as StoreResult};
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::Rule;
use crate::modules::accounts::model::{Act, User};

pub async fn own(app: &App, user: User) -> ApiResult<Option<Request>> {
    Ok(app.store(move |s| s.administration_request(&user.id)).await?)
}

pub async fn ask(app: &App, user: User, form: Form) -> ApiResult<Option<Request>> {
    let draft = form.check()?;
    app.limiter.check(Rule::AdministrationRequest, &user.id).map_err(ApiError::rate_limited)?;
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

pub async fn decide(app: &App, admin: User, id: String, body: Decision) -> ApiResult<()> {
    let (state, reason) = body.check()?;
    let act = Act { at: real_now(), admin: admin.id, reason };
    let is_done = app.store(move |s| s.decide_administration_request(&id, state, &act)).await?;
    is_done.then_some(()).ok_or_else(|| ApiError::not_found("no request is waiting"))
}

pub fn exported(store: &Database, user_id: &str) -> StoreResult<Option<RequestView>> {
    Ok(store.administration_request(user_id)?.map(Into::into))
}
