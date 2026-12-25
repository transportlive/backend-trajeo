//! Boards of an account, their display links, and what the screens receive.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use super::figures::compute;
use super::model::{Board, Content, Displayed, LENGTH, PREFIX, most_boards};
use super::response::{BoardList, BoardView, NewLink, Shown};
use super::scope;
use super::televisions::model as television;
use super::televisions::response::TelevisionView;
use super::televisions::service::{screen_key, view as television_view};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::{Database, Result as StoreResult};
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::limits::rate::Rule;
use crate::core::random::{random_id, random_token};
use crate::core::time::local_day;
use crate::modules::accounts::model::User;

/// Screens ask every 15 seconds: two that show the same share one computation.
const FRESH: Duration = Duration::from_secs(10);

pub(super) fn missing() -> ApiError {
    ApiError::not_found("no such board")
}

fn view(app: &App, mut board: Board) -> BoardView {
    let on = app.displays.is_on(&board.id, real_now());
    let televisions = std::mem::take(&mut board.televisions).into_iter();
    BoardView::new(board, on, televisions.map(|one| television_view(app, one)).collect())
}

pub(super) fn allow(user: &User, content: &Content) -> ApiResult<()> {
    let is_allowed = content.is_for(user.kind);
    is_allowed.then_some(()).ok_or_else(|| ApiError::forbidden("not for this kind of account"))
}

fn limit(app: &App, user: &User) -> ApiResult<()> {
    app.limiter.check(Rule::Boards, &user.id).map_err(ApiError::rate_limited)
}

pub async fn list(app: &App, user: User) -> ApiResult<BoardList> {
    let limit = most_boards(user.kind);
    let found = app.store(move |s| s.boards(&user.id)).await?;
    Ok(BoardList { items: found.into_iter().map(|board| view(app, board)).collect(), limit })
}

pub(super) async fn board(app: &App, user_id: String, id: String) -> ApiResult<Board> {
    app.store(move |s| s.board(&user_id, &id)).await?.ok_or_else(missing)
}

pub async fn read(app: &App, user: User, id: String) -> ApiResult<BoardView> {
    Ok(view(app, board(app, user.id, id).await?))
}

pub async fn create(
    app: &App,
    user: User,
    (name, content): (String, Content),
) -> ApiResult<BoardView> {
    limit(app, &user)?;
    allow(&user, &content)?;
    scope::check(&app.state().timetable, &app.carriers, &content)?;
    let now = real_now();
    let board = Board {
        id: random_id(),
        name,
        content,
        created_at: now,
        updated_at: now,
        link_created_at: None,
        link_used: None,
        televisions: Vec::new(),
    };
    let (row, most) = (board.clone(), most_boards(user.kind));
    if !app.store(move |s| s.add_board(&user.id, &row, most)).await? {
        return Err(ApiError::quota(format!("at most {most} boards")));
    }
    Ok(view(app, board))
}

pub async fn change(
    app: &App,
    user: User,
    id: String,
    (name, content): (String, Content),
) -> ApiResult<BoardView> {
    limit(app, &user)?;
    allow(&user, &content)?;
    scope::check(&app.state().timetable, &app.carriers, &content)?;
    let (owner, wanted) = (user.id.clone(), id.clone());
    let work = move |s: &Database| s.change_board(&owner, &wanted, (&name, &content), real_now());
    if !app.store(work).await? {
        return Err(missing());
    }
    read(app, user, id).await
}

pub async fn delete(app: &App, user: User, id: String) -> ApiResult<()> {
    let is_gone = app.store(move |s| s.delete_board(&user.id, &id)).await?;
    is_gone.then_some(()).ok_or_else(missing)
}

/// The secrets are random, so a plain hash is enough to store them.
pub(super) fn secret_hash(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

/// The hash of a secret, if it looks like one of ours.
pub(super) fn plausible_hash(secret: Option<&str>, prefix: &str) -> Option<[u8; 32]> {
    let is_plausible = |secret: &&str| {
        secret.len() == LENGTH
            && secret.starts_with(prefix)
            && secret.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    secret.filter(is_plausible).map(secret_hash)
}

/// Makes a link, or another one: the screens that have the old one stop. The televisions
/// connected with a code have a secret of their own, and go on.
pub async fn make_link(app: &App, user: User, id: String) -> ApiResult<NewLink> {
    limit(app, &user)?;
    allow(&user, &board(app, user.id.clone(), id.clone()).await?.content)?;
    let secret = format!("{PREFIX}{}", random_token());
    let (hash, owner, wanted) = (secret_hash(&secret), user.id.clone(), id.clone());
    let most = most_boards(user.kind);
    let work = move |s: &Database| {
        let is_shown = s.boards(&owner)?.iter().take(most as usize).any(|b| b.id == wanted);
        let is_made = is_shown && s.set_board_link(&owner, &wanted, Some(&hash), real_now())?;
        Ok((is_shown, is_made))
    };
    match app.store(work).await? {
        (true, true) => {}
        (true, false) => return Err(missing()),
        (false, _) => {
            return Err(ApiError::quota(format!("only the {most} oldest boards are shown")));
        }
    }
    Ok(NewLink { secret, board: read(app, user, id).await? })
}

pub async fn revoke_link(app: &App, user: User, id: String) -> ApiResult<()> {
    let done = app.store(move |s| s.set_board_link(&user.id, &id, None, real_now())).await?;
    done.then_some(()).ok_or_else(missing)
}

/// The figures, computed once for all those that ask the same at the same time.
async fn figures(app: &Arc<App>, content: &Content) -> ApiResult<Arc<RawValue>> {
    let question = content.question();
    let key = serde_json::to_string(&question).map_err(ApiError::internal)?;
    let place = app.board_answers.place(&key, FRESH);
    let shared = app.clone();
    let work = || async {
        let work = move |stop: &AtomicBool| compute(&shared, &question, stop);
        app.board_slots.try_run(PATIENCE, work).await?.ok_or_else(ApiError::busy)?
    };
    place.get_or_try_init(work).await.cloned()
}

pub async fn preview(app: &Arc<App>, user: User, content: Content) -> ApiResult<Arc<RawValue>> {
    limit(app, &user)?;
    allow(&user, &content)?;
    scope::check(&app.state().timetable, &app.carriers, &content)?;
    figures(app, &content).await
}

/// For a screen that only has the secret of a link, or its own. Whatever is wrong, the
/// answer is the same: it does not tell why a board is not shown any more.
pub async fn display(app: &Arc<App>, client: &Client, secret: Option<&str>) -> ApiResult<Shown> {
    let ended = || ApiError::unauthorized().coded("link_ended", "this link opens no board");
    let link = plausible_hash(secret, PREFIX);
    let own = plausible_hash(secret, television::PREFIX);
    let now = real_now();
    let work = move |s: &Database| {
        let found = match (link, own) {
            (Some(hash), _) => s.displayed_board(&hash)?,
            (_, Some(hash)) => s.television_board(&hash)?,
            _ => None,
        };
        let Some(shown) = found.filter(Displayed::is_allowed) else { return Ok(None) };
        let (today, board) = (local_day(now), shown.board);
        let screen = match shown.television {
            Some(own) => {
                if own.used != Some(today) {
                    s.touch_television(&own.id, &shown.owner, today)?;
                }
                screen_key(&own.id)
            }
            None => {
                if board.link_used != Some(today) {
                    s.touch_board_link(&board.id, &shown.owner, today)?;
                }
                board.id.clone()
            }
        };
        Ok(Some((board, screen)))
    };
    let (board, screen) = app.store(work).await?.ok_or_else(ended)?;
    // One screen asks four times a minute, and a shop may have some with the same
    // link. Whoever else has it uses up an allowance of his own, unless many join in.
    let place = format!("{screen}|{}", client.network);
    app.limiter.check(Rule::Display, &place).map_err(ApiError::rate_limited)?;
    app.limiter.check(Rule::DisplayTotal, &screen).map_err(ApiError::rate_limited)?;
    app.displays.note(&screen, now);
    let data = figures(app, &board.content).await?;
    let (Content::Departures { theme, language, .. } | Content::Watch { theme, language, .. }) =
        board.content;
    Ok(Shown { name: board.name, theme, language, data })
}

pub fn exported(store: &Database, user_id: &str) -> StoreResult<Vec<BoardView>> {
    let boards = store.boards(user_id)?.into_iter().map(|mut board| {
        let televisions = std::mem::take(&mut board.televisions).into_iter();
        let copies = televisions.map(|one| TelevisionView::new(one, false)).collect();
        BoardView::new(board, false, copies)
    });
    Ok(boards.collect())
}
