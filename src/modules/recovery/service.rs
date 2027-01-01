//! Forgotten passwords, and the proof of an address.

use super::dto::{Forgotten, LinkBody, NewPassword, OpenBody, is_token};
use super::model::{Opened, Opening};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::Database;
use crate::core::http::extract::{Client, DeviceId};
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::Rule;
use crate::modules::accounts::model::User;
use crate::modules::accounts::response::{Session, UserView};
use crate::modules::accounts::service::{
    check_password, clean_address, hash, open_session, remember_device,
};
use crate::modules::mail::model::Part;
use crate::modules::mail::service::{ask_for_proof, link_hash};

fn check_mail(app: &App) -> ApiResult<()> {
    if app.post.is_on() { Ok(()) } else { Err(ApiError::disabled("mail")) }
}

/// One answer for a link that never was, that was used, or that is too old.
fn bad_link() -> ApiError {
    ApiError::missing("link_expired", "this link does not work any more")
}

/// Writes the question down, and nothing else: whether an account has this address is
/// only looked up later, by the task that sends. Neither the answer nor its time says it.
pub async fn forgotten(
    app: &App,
    client: &Client,
    device: DeviceId,
    body: Forgotten,
) -> ApiResult<()> {
    check_mail(app)?;
    client.check(app, Rule::Mail)?;
    let email = clean_address(&body.email).ok_or_else(|| ApiError::bad_request("invalid email"))?;
    let work = move |s: &Database| s.ask_password(&email, device.0, real_now());
    let is_noted = app.store(work).await?;
    is_noted.then_some(()).ok_or_else(|| ApiError::unavailable("too many questions are waiting"))
}

/// The account of a link. Costs the same count as signing in.
async fn open(app: &App, client: &Client, device: &DeviceId, token: &str) -> ApiResult<Opened> {
    client.check(app, Rule::Credentials)?;
    if !is_token(token) {
        return Err(bad_link());
    }
    let (link, name, tokens) = (link_hash(token), device.0.clone(), app.tokens.clone());
    let work = move |s: &Database| {
        let Some(id) = s.password_link(&link, real_now())? else { return Ok(None) };
        let Some(user) = s.user(&id)? else { return Ok(None) };
        let is_known = match name {
            Some(name) => s.is_known_device(&id, &tokens.pseudonym(&["known", &id, &name]))?,
            None => false,
        };
        Ok(Some(Opened { is_theirs: user.verified_at.is_some() || is_known, user }))
    };
    app.store(work).await?.ok_or_else(bad_link)
}

/// First opening of a link: from now on only the key of this page works, since the
/// browser keeps the address, with the secret of the e-mail, in its history. Says what
/// the link gives, and does not use it.
///
/// A program that checks e-mails and follows links does not run the page: it opens
/// nothing.
pub async fn look(app: &App, client: &Client, device: DeviceId, body: OpenBody) -> ApiResult<bool> {
    client.check(app, Rule::Credentials)?;
    if !is_token(&body.token) {
        return Err(bad_link());
    }
    if !is_token(&body.key) || body.key == body.token {
        return Err(ApiError::bad_request("key must be new, and made like the secret of a link"));
    }
    let (link, key) = (link_hash(&body.token), link_hash(&body.key));
    match app.store(move |s| s.open_link(&link, &key, real_now())).await? {
        Opening::Done => Ok(open(app, client, &device, &body.key).await?.is_theirs),
        Opening::Elsewhere => {
            Err(ApiError::conflict("link_opened", "this link was opened before, in another page"))
        }
        Opening::Unknown => Err(bad_link()),
    }
}

pub async fn reset(
    app: &App,
    client: &Client,
    device: DeviceId,
    body: NewPassword,
) -> ApiResult<Session> {
    let opened = open(app, client, &device, &body.token).await?;
    if !opened.is_theirs {
        return Err(ApiError::conflict(
            "address_unproven",
            "this address was never confirmed: the link only takes it back",
        ));
    }
    // Before the link is used: a refused password can be typed again.
    check_password(&body.new_password, &opened.user.email)?;
    let password = hash(app, body.new_password).await?;
    let link = link_hash(&body.token);
    let work = move |s: &Database| {
        let changed = s.reset_password(&link, &password, real_now())?;
        changed.map_or(Ok(None), |id| s.user(&id))
    };
    let user = app.store(work).await?.ok_or_else(bad_link)?;
    remember_device(app, &user, device).await?;
    open_session(app, &user).await
}

/// For whoever finds that another person signed up with their address.
pub async fn take_back(app: &App, client: &Client, body: LinkBody) -> ApiResult<()> {
    client.check(app, Rule::Credentials)?;
    if !is_token(&body.token) {
        return Err(bad_link());
    }
    let link = link_hash(&body.token);
    let is_done = app.store(move |s| s.take_address_back(&link, real_now())).await?;
    is_done.then_some(()).ok_or_else(bad_link)
}

/// Sends the link again.
pub async fn send_proof(app: &App, client: &Client, user: User) -> ApiResult<()> {
    check_mail(app)?;
    if user.verified_at.is_some() {
        return Err(ApiError::conflict("already_verified", "this address is confirmed"));
    }
    app.limiter.check(Rule::MailAccount, &user.id).map_err(ApiError::rate_limited)?;
    client.check(app, Rule::MailProof)?;
    let mailbox = app.post.mailbox(&user.email);
    let account = app.tokens.pseudonym(&["mail", &user.id]);
    let limit = app.post.daily_limit();
    let work = move |s: &Database| {
        let now = real_now();
        // Rather than promise a message that would wait for hours.
        if !s.mail_shares(limit, now)?.iter().any(|share| share.is_open(Part::Address)) {
            return Ok(Err(ApiError::unavailable("no confirmation leaves any more today")));
        }
        // The count of a mailbox: somebody else may have used it up.
        if !s.may_receive(&mailbox, &account, now)? {
            return Ok(Err(ApiError::rate_limited(3_600)));
        }
        ask_for_proof(s, &user.id, now)?;
        Ok(Ok(()))
    };
    app.store(work).await?
}

/// With a session of the account: otherwise the owner of a mailbox could confirm, by
/// opening a link, the account that a stranger made with their address.
pub async fn verify(app: &App, client: &Client, user: User, body: LinkBody) -> ApiResult<UserView> {
    client.check(app, Rule::Credentials)?;
    if !is_token(&body.token) {
        return Err(bad_link());
    }
    let link = link_hash(&body.token);
    let work = move |s: &Database| {
        let is_done = s.verify_address(&user.id, &link, real_now())?;
        if is_done { s.user(&user.id) } else { Ok(None) }
    };
    let user = app.store(work).await?.ok_or_else(bad_link)?;
    Ok(UserView::from(&user))
}
