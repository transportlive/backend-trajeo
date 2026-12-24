//! Receives the requests, and lets the moderators read and settle them.

use super::dto::{ChangeBody, Form, Refusal};
use super::model::{Contribution, Kept, State};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::{Rule, truncated};

/// Origin of the site with the form. `None`: the form is closed.
pub fn site(app: &App) -> Option<&str> {
    app.config.site.project.as_deref().filter(|_| app.config.site.contributions)
}

/// A browser always tells which site a form comes from: another site cannot use
/// its visitors to write here. A program tells what it wants, and is only held by
/// the limits.
pub fn check_sender(app: &App, origin: Option<&str>, is_form: bool) -> Result<(), Refusal> {
    let refuse = || Err(Refusal::new("form", ApiError::forbidden("not from this site")));
    let Some(origin) = origin else { return if is_form { refuse() } else { Ok(()) } };
    let site = &app.config.site;
    let is_known = [&site.project, &site.url].into_iter().flatten().any(|known| known == origin)
        || app.config.cors_origins.iter().any(|known| known.as_bytes() == origin.as_bytes());
    if is_known { Ok(()) } else { refuse() }
}

pub async fn receive(app: &App, client: &Client, form: Form) -> Result<(), Refusal> {
    let later = |error| Refusal::new("later", error);
    // First what costs nothing to the sender: a mistake does not use the allowance.
    let draft = form.check()?;
    client.check(app, Rule::Contribution).map_err(later)?;
    // Ten rented addresses are often neighbours: together they must not use up what
    // everybody shares.
    let block = client.network.parse().map_or(client.network.clone(), truncated);
    let shares = [(Rule::ContributionBlock, block), (Rule::ContributionTotal, String::new())];
    shares
        .iter()
        .try_for_each(|(rule, key)| app.limiter.check(*rule, key))
        .map_err(|seconds| later(ApiError::rate_limited(seconds)))?;
    let kept = app.store(move |store| store.add_contribution(&draft, real_now())).await;
    match kept.map_err(|error| later(error.into()))? {
        Kept::Added | Kept::Known => Ok(()),
        Kept::Full => Err(later(ApiError::unavailable("too many requests are waiting"))),
    }
}

fn missing() -> ApiError {
    ApiError::not_found("no such request")
}

/// Part of the list, and how many are new.
pub async fn list(
    app: &App,
    state: Option<State>,
    (offset, limit): (u32, u32),
) -> ApiResult<(Vec<Contribution>, u32)> {
    let work = app.store(move |store| {
        Ok((store.contributions(state, offset, limit)?, store.waiting_contributions()?))
    });
    Ok(work.await?)
}

pub async fn read(app: &App, id: String) -> ApiResult<Contribution> {
    app.store(move |store| store.contribution(&id)).await?.ok_or_else(missing)
}

pub async fn change(
    app: &App,
    moderator: String,
    id: String,
    body: ChangeBody,
) -> ApiResult<Contribution> {
    let change = body.check()?;
    let work = app.store(move |store| {
        store.change_contribution(&id, &change, &moderator, real_now())?;
        store.contribution(&id)
    });
    work.await?.ok_or_else(missing)
}

pub async fn delete(app: &App, moderator: String, id: String) -> ApiResult<()> {
    let work = app.store(move |store| store.delete_contribution(&id, &moderator, real_now()));
    if work.await? { Ok(()) } else { Err(missing()) }
}
