//! Changes the accounts of others, and says how much the service is used.

use std::sync::atomic::Ordering;

use super::dto::{ActBody, KindBody};
use super::model::{Account, Counted, Entry, Search};
use super::response::{AccountDetail, AccountView, ActCopy, Statistics};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::{Database, Result as StoreResult};
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult};
use crate::core::time::local_day;
use crate::modules::accounts::model::{Act, Acted, User};
use crate::modules::accounts::service::confirm;
use crate::modules::photos::service::delete_files;

/// Lines of the log next to an account, then in the copy that a person asks for.
const LAST: (u32, u32) = (0, 100);
const WHOLE: (u32, u32) = (0, u32::MAX);

fn missing() -> ApiError {
    ApiError::not_found("no such account")
}

fn refusal(outcome: &Acted) -> ApiError {
    match outcome {
        Acted::LastAdmin => {
            ApiError::conflict("last_admin", "the service needs one admin: name another one first")
        }
        Acted::OtherAdmin => ApiError::denied(
            "other_admin",
            "another admin is changed on the server only, with the command set-admin",
        ),
        Acted::NotAdmin => ApiError::forbidden("admins only"),
        Acted::Unknown | Acted::Done | Acted::Same => missing(),
    }
}

pub async fn search(app: &App, search: Search, bounds: (u32, u32)) -> ApiResult<Vec<Account>> {
    Ok(app.store(move |s| s.search_accounts(&search, bounds)).await?)
}

/// The page of an account, with its whole address: counted, for the log of the day.
pub async fn open(app: &App, admin: User, id: String) -> ApiResult<AccountDetail> {
    let detail = read(app, id).await?;
    app.store(move |s| s.count_opened(&admin.id, local_day(real_now()))).await?;
    Ok(detail)
}

async fn read(app: &App, id: String) -> ApiResult<AccountDetail> {
    let work = move |s: &Database| {
        let Some(account) = s.account(&id)? else { return Ok(None) };
        Ok(Some((account, s.admin_log(Some(&id), LAST)?)))
    };
    let (account, log) = app.store(work).await?.ok_or_else(missing)?;
    let log = log.into_iter().map(Into::into).collect();
    Ok(AccountDetail { account: AccountView::whole(account), log })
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
        refused => Err(refusal(&refused)),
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

/// With the password too: a stolen session must not free an account of the thief.
pub async fn reactivate(
    app: &App,
    client: &Client,
    admin: User,
    id: String,
    password: Option<String>,
) -> ApiResult<AccountDetail> {
    confirm(app, client, &admin, password).await?;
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
        let done = s.delete_user_as(&id, &act)?;
        if done.is_ok() {
            s.compact_or_warn();
        }
        Ok(done)
    };
    let photos = app.store(work).await?.map_err(|refused| refusal(&refused))?;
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
    let limit = app.post.daily_limit();
    let work = move |s: &Database| {
        Ok((s.totals()?, s.usage_since(today - days + 1)?, s.mail_shares(limit, real_now())?))
    };
    let (totals, found, emails) = app.store(work).await?;
    let emails = app.post.is_on().then_some(emails);
    let live = app.sockets.load(Ordering::Relaxed);
    Ok(Statistics::new(totals, &found, today, live, app.displays.count(real_now()), emails))
}

/// What was done to the account of a person.
pub fn exported(store: &Database, user_id: &str) -> StoreResult<Vec<ActCopy>> {
    Ok(store.admin_log(Some(user_id), WHOLE)?.into_iter().map(Into::into).collect())
}

/// What a person did as an admin. Not to whom: that is about somebody else.
pub fn exported_acts(store: &Database, user_id: &str) -> StoreResult<Vec<ActCopy>> {
    Ok(store.acts_of(user_id)?.into_iter().map(Into::into).collect())
}
