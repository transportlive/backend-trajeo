//! Changes the accounts of others, and says how much the service is used.

use std::sync::atomic::Ordering;

use super::dto::{ActBody, KindBody};
use super::model::{Account, Counted, Entry, Search};
use super::response::{AccountDetail, ActCopy, Statistics};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::{Database, Result as StoreResult, StoreError};
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult};
use crate::core::time::local_day;
use crate::modules::accounts::model::{Act, Acted, User};
use crate::modules::accounts::service::confirm;
use crate::modules::photos::service::delete_files;

/// Lines of the log next to an account, and in the copy that a person asks for.
const LAST: (u32, u32) = (0, 100);

fn missing() -> ApiError {
    ApiError::not_found("no such account")
}

fn last_admin() -> ApiError {
    ApiError::conflict("last_admin", "the service needs one admin: name another one first")
}

pub async fn search(app: &App, search: Search, bounds: (u32, u32)) -> ApiResult<Vec<Account>> {
    Ok(app.store(move |s| s.search_accounts(&search, bounds)).await?)
}

pub async fn read(app: &App, id: String) -> ApiResult<AccountDetail> {
    let work = move |s: &Database| {
        let Some(account) = s.account(&id)? else { return Ok(None) };
        Ok(Some((account, s.admin_log(Some(&id), LAST)?)))
    };
    let (account, log) = app.store(work).await?.ok_or_else(missing)?;
    let log = log.into_iter().map(Into::into).collect();
    Ok(AccountDetail { account: account.into(), log })
}

/// Checks the password, then what the act is.
async fn prepare(app: &App, client: &Client, admin: &User, body: ActBody) -> ApiResult<Act> {
    let (reason, password) = body.check()?;
    confirm(app, client, admin, password).await?;
    Ok(Act { at: real_now(), admin: admin.id.clone(), reason })
}

async fn change(
    app: &App,
    id: String,
    work: impl FnOnce(&Database, &str) -> StoreResult<Acted> + Send + 'static,
) -> ApiResult<AccountDetail> {
    let wanted = id.clone();
    match app.store(move |s| work(s, &id)).await? {
        Acted::Done | Acted::Same => read(app, wanted).await,
        Acted::Unknown => Err(missing()),
        Acted::LastAdmin => Err(last_admin()),
    }
}

pub async fn set_kind(
    app: &App,
    client: &Client,
    admin: User,
    id: String,
    body: KindBody,
) -> ApiResult<AccountDetail> {
    let kind = body.kind.into();
    let act = prepare(app, client, &admin, body.act).await?;
    change(app, id, move |s, id| s.set_kind(id, kind, &act)).await
}

pub async fn suspend(
    app: &App,
    client: &Client,
    admin: User,
    id: String,
    body: ActBody,
) -> ApiResult<AccountDetail> {
    let act = prepare(app, client, &admin, body).await?;
    change(app, id, move |s, id| s.suspend(id, &act)).await
}

/// Gives back what a suspension took: no password for that.
pub async fn reactivate(app: &App, admin: User, id: String) -> ApiResult<AccountDetail> {
    let act = Act { at: real_now(), admin: admin.id, reason: String::new() };
    change(app, id, move |s, id| s.reactivate(id, &act)).await
}

pub async fn delete(
    app: &App,
    client: &Client,
    admin: User,
    id: String,
    body: ActBody,
) -> ApiResult<()> {
    let act = prepare(app, client, &admin, body).await?;
    let work = move |s: &Database| {
        if s.account(&id)?.is_none() {
            return Ok(None);
        }
        let photos = s.erase_user(&id, Some(&act))?;
        s.compact_or_warn();
        Ok(Some(photos))
    };
    let photos = match app.store(work).await {
        Err(StoreError::Conflict) => return Err(last_admin()),
        done => done?.ok_or_else(missing)?,
    };
    delete_files(app, photos).await.map_err(ApiError::internal)
}

pub async fn log(app: &App, bounds: (u32, u32)) -> ApiResult<Vec<Entry>> {
    Ok(app.store(move |s| s.admin_log(None, bounds)).await?)
}

fn counted(app: &App) -> Counted {
    let (requests, errors) = app.usage.take();
    Counted {
        requests,
        errors,
        live: app.sockets.load(Ordering::Relaxed),
        displays: app.displays.count(real_now()),
    }
}

/// Moves the counters to the totals of the day. Blocking.
pub fn settle(app: &App, store: &Database) -> StoreResult<()> {
    let counted = counted(app);
    store.add_usage(local_day(real_now()), &counted).inspect_err(|_| {
        app.usage.give_back((counted.requests, counted.errors));
    })
}

pub async fn statistics(app: &App, days: i32) -> ApiResult<Statistics> {
    let today = local_day(real_now());
    let work = move |s: &Database| Ok((s.totals()?, s.usage_since(today - days + 1)?));
    let (totals, found) = app.store(work).await?;
    let live = app.sockets.load(Ordering::Relaxed);
    Ok(Statistics::new(totals, &found, today, live, app.displays.count(real_now())))
}

/// What was done to the account of a person.
pub fn exported(store: &Database, user_id: &str) -> StoreResult<Vec<ActCopy>> {
    Ok(store.admin_log(Some(user_id), LAST)?.into_iter().map(Into::into).collect())
}
