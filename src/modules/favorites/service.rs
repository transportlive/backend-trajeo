//! Reading and changing the favourites of a user.

use serde::Serialize;

use super::dto::FavoriteBody;
use super::model::{Favorite, FavoriteKind};
use super::response::FavoriteView;
use crate::app::App;
use crate::core::database::{self, Database};
use crate::core::http::{ApiError, ApiResult};

pub async fn list(app: &App, user_id: String) -> ApiResult<Vec<Favorite>> {
    Ok(app.store(move |s| s.favorites(&user_id)).await?)
}

pub async fn get(app: &App, user_id: String, kind: FavoriteKind, id: &str) -> ApiResult<Favorite> {
    let list = list(app, user_id).await?;
    let found = list.into_iter().find(|f| f.kind == kind && f.id == id);
    found.ok_or_else(|| ApiError::not_found("not a favourite"))
}

pub async fn put(
    app: &App,
    user_id: String,
    kind: FavoriteKind,
    id: String,
    body: FavoriteBody,
) -> ApiResult<Favorite> {
    let state = app.state();
    let known = match kind {
        FavoriteKind::Route => state.timetable.find_route(&id),
        FavoriteKind::Stop => state.timetable.find_stop(&id),
    };
    if known.is_none() {
        return Err(ApiError::not_found("unknown route or stop"));
    }
    let favorite = Favorite { created_at: app.clock.now(), ..body.check(user_id, kind, id)? };
    let row = favorite.clone();
    let saved = app.store(move |s| s.put_favorite(&row)).await?;
    let created_at = saved.ok_or_else(|| ApiError::quota("at most 100 favourites"))?;
    Ok(Favorite { created_at, ..favorite })
}

pub async fn delete(app: &App, user_id: String, kind: FavoriteKind, id: String) -> ApiResult<()> {
    app.store(move |s| s.delete_favorite(&user_id, kind, &id)).await?;
    Ok(())
}

/// For the copy of everything that is held about a user. Blocking.
pub fn exported(store: &Database, user_id: &str) -> database::Result<Vec<impl Serialize + use<>>> {
    Ok(store.favorites(user_id)?.iter().map(FavoriteView::from).collect())
}
