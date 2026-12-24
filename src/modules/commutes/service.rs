//! Reading and changing the commutes of a user.

use serde::Serialize;

use super::dto::CommuteBody;
use super::model::Commute;
use super::response::CommuteView;
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::{self, Database};
use crate::core::http::{ApiError, ApiResult};

fn no_such() -> ApiError {
    ApiError::not_found("no such commute")
}

pub async fn list(app: &App, user_id: String) -> ApiResult<Vec<Commute>> {
    Ok(app.store(move |s| s.commutes(&user_id)).await?)
}

pub async fn add(app: &App, user_id: String, body: CommuteBody) -> ApiResult<Commute> {
    let commute = body.apply(None, &app.state().timetable)?;
    let row = commute.clone();
    if !app.store(move |s| s.add_commute(&user_id, &row, real_now())).await? {
        return Err(ApiError::quota("at most 5 commutes"));
    }
    Ok(commute)
}

pub async fn change(app: &App, user_id: String, id: &str, body: CommuteBody) -> ApiResult<Commute> {
    let old = list(app, user_id.clone()).await?.into_iter().find(|c| c.id == id);
    let commute = body.apply(Some(old.ok_or_else(no_such)?), &app.state().timetable)?;
    let row = commute.clone();
    let changed = app.store(move |s| s.update_commute(&user_id, &row)).await?;
    changed.then_some(commute).ok_or_else(no_such)
}

pub async fn delete(app: &App, user_id: String, id: String) -> ApiResult<()> {
    let deleted = app.store(move |s| s.delete_commute(&user_id, &id)).await?;
    deleted.then_some(()).ok_or_else(no_such)
}

/// For the copy of everything that is held about a user. Blocking.
pub fn exported(store: &Database, user_id: &str) -> database::Result<Vec<impl Serialize + use<>>> {
    Ok(store.commutes(user_id)?.iter().map(CommuteView::from).collect())
}
