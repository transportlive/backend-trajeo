//! Reading and changing the favourites of a user.

use super::dto::FavoriteBody;
use super::model::{Favorite, FavoriteKind};
use crate::app::App;
use crate::core::http::{ApiError, ApiResult};

const MAX_FAVORITES: usize = 100;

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
    let saved = app
        .store(move |s| {
            let existing = s.favorites(&favorite.user_id)?;
            let same = existing.iter().find(|f| f.kind == favorite.kind && f.id == favorite.id);
            if same.is_none() && existing.len() >= MAX_FAVORITES {
                return Ok(None);
            }
            let created_at = same.map_or(favorite.created_at, |f| f.created_at);
            let favorite = Favorite { created_at, ..favorite };
            s.put_favorite(&favorite)?;
            Ok(Some(favorite))
        })
        .await?;
    saved.ok_or_else(|| ApiError::bad_request("too many favourites"))
}

pub async fn delete(app: &App, user_id: String, kind: FavoriteKind, id: String) -> ApiResult<()> {
    app.store(move |s| s.delete_favorite(&user_id, kind, &id)).await?;
    Ok(())
}
