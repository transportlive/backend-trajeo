//! From the code on a television to its board.

use std::sync::Arc;

use super::super::model::most_boards;
use super::super::service::{allow, board, missing, plausible_hash, secret_hash};
use super::codes::Found;
use super::model::{PREFIX, Television, WAITING_PREFIX, most_televisions};
use super::repository::NewTelevision;
use super::response::{Awaited, FoundView, Opened, TelevisionView};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::Database;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::{Rule, truncated};
use crate::core::random::{random_id, random_token};
use crate::modules::accounts::model::User;

/// The same whatever is wrong with a code: never made, run out or already used.
fn unknown() -> ApiError {
    ApiError::missing("unknown_code", "no television shows this code now")
}

fn ended() -> ApiError {
    ApiError::unauthorized().coded("code_ended", "this code is over, ask for another one")
}

/// Which screen is on, among links and televisions.
pub fn screen_key(id: &str) -> String {
    format!("television {id}")
}

pub fn view(app: &App, television: Television) -> TelevisionView {
    let on = app.displays.is_on(&screen_key(&television.id), real_now());
    TelevisionView::new(television, on)
}

/// For a television without anything: a code to show, and a secret to keep.
pub fn open(app: &App, client: &Client) -> ApiResult<Opened> {
    client.check(app, Rule::TelevisionCode)?;
    let secret = format!("{WAITING_PREFIX}{}", random_token());
    let block = client.network.parse().map_or(client.network.clone(), truncated);
    let place = (client.network.as_str(), block.as_str());
    let code = app.television_codes.open(secret_hash(&secret), place, real_now());
    code.map(|code| Opened::new(code, secret)).ok_or_else(|| ApiError::busy().after(60))
}

/// Has somebody typed the code? Then the television gets the secret of its board. It is
/// made now: the server never keeps it, not even while it waits to be fetched.
pub async fn wait(app: &App, secret: Option<&str>) -> ApiResult<Awaited> {
    let waiting = plausible_hash(secret, WAITING_PREFIX).ok_or_else(ended)?;
    let now = real_now();
    if app.television_codes.is_waiting(&waiting, now) {
        return Ok(Awaited { secret: None });
    }
    let work = move |s: &Database| {
        // Read first: a flood of old secrets does not take the only writer.
        if !s.is_television_connected(&waiting, now)? {
            return Ok(None);
        }
        let secret = format!("{PREFIX}{}", random_token());
        Ok(s.claim_television(&waiting, &secret_hash(&secret), now)?.then_some(secret))
    };
    let secret = app.store(work).await?.ok_or_else(ended)?;
    Ok(Awaited { secret: Some(secret) })
}

/// Each try counts, and a right code gives it back: only guesses use up the allowance.
fn guess(app: &App, client: &Client, user: &User) -> ApiResult<()> {
    // The address first: what its neighbours used up does not cost the account a try.
    client.check(app, Rule::TelevisionGuessNetwork)?;
    app.limiter.check(Rule::TelevisionGuess, &user.id).map_err(ApiError::rate_limited)
}

fn give_back(app: &App, client: &Client, user: &User) {
    app.limiter.refund(Rule::TelevisionGuess, &user.id);
    client.charge(app, Rule::TelevisionGuessNetwork, -1.0);
}

/// What the owner sees before he confirms. Connects nothing.
pub fn find(app: &App, client: &Client, user: &User, code: Option<String>) -> ApiResult<FoundView> {
    guess(app, client, user)?;
    let code = code.ok_or_else(unknown)?;
    let found: Option<Found> = app.television_codes.find(&code, &client.network, real_now());
    let found = found.ok_or_else(unknown)?;
    give_back(app, client, user);
    Ok(FoundView::new(code, &found))
}

enum Outcome {
    Connected(Television),
    Unknown,
    /// The board is above what the account may show.
    Hidden,
    Full,
}

pub async fn connect(
    app: &Arc<App>,
    client: &Client,
    user: User,
    board_id: String,
    (code, name): (Option<String>, String),
) -> ApiResult<TelevisionView> {
    allow(&user, &board(app, user.id.clone(), board_id.clone()).await?.content)?;
    guess(app, client, &user)?;
    let code = code.ok_or_else(unknown)?;
    let (shared, owner) = (app.clone(), user.id.clone());
    let (boards, most) = (most_boards(user.kind), most_televisions(user.kind));
    // All in one piece on a blocking thread: it goes to its end even if the person
    // leaves, and the code is either used or given back.
    let work = move |s: &Database| {
        let now = real_now();
        let Some(taken) = shared.television_codes.take(&code, now) else {
            return Ok(Outcome::Unknown);
        };
        if !s.boards(&owner)?.iter().take(boards as usize).any(|b| b.id == board_id) {
            return Ok(Outcome::Hidden);
        }
        let new = Television { id: random_id(), board_id, name, created_at: now, used: None };
        let row = NewTelevision { television: &new, user_id: &owner, waiting: &taken.secret, most };
        if !s.add_television(&row)? {
            return Ok(Outcome::Full);
        }
        taken.done();
        Ok(Outcome::Connected(new))
    };
    let outcome = app.store(work).await?;
    if !matches!(outcome, Outcome::Unknown) {
        give_back(app, client, &user);
    }
    match outcome {
        Outcome::Connected(television) => Ok(view(app, television)),
        Outcome::Unknown => Err(unknown()),
        Outcome::Hidden => {
            Err(ApiError::quota(format!("only the {boards} oldest boards are shown")))
        }
        Outcome::Full => Err(ApiError::quota(format!("at most {most} televisions"))),
    }
}

pub async fn disconnect(app: &App, user: User, board: String, id: String) -> ApiResult<()> {
    let gone = app.store(move |s| s.disconnect_television(&user.id, &board, &id)).await?;
    gone.then_some(()).ok_or_else(missing)
}

/// The television lets go of its board by itself: it was given away, or shows the wrong one.
pub async fn leave(app: &App, secret: Option<&str>) -> ApiResult<()> {
    let hash = plausible_hash(secret, PREFIX).ok_or_else(ApiError::unauthorized)?;
    // Gone already is as good.
    app.store(move |s| s.leave_television(&hash)).await?;
    Ok(())
}
