//! The copy of a user's data, and their deletion.

use serde::Serialize;

use super::model::Holdings;
use super::response::Export;
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::http::{ApiError, ApiResult};
use crate::modules::accounts::model::User;
use crate::modules::accounts::service::confirm;
use crate::modules::photos::service::{all_of, delete_files};
use crate::modules::{api_tokens, commutes, favorites, zones};

/// Everything held about the user (GDPR articles 15 and 20).
pub async fn export(app: &App, user: User) -> ApiResult<impl Serialize + use<>> {
    let export = app
        .store(move |s| {
            let id = user.id.clone();
            let holdings = Holdings {
                activity: s.activity(&id)?,
                devices: s.devices(&id)?,
                notifications: s.sent_notifications(&id)?,
                progress: s.progress(&id)?,
                reports: s.reports_of(&id)?,
                confirmations: s.confirmation_days(&id)?,
                photos: all_of(s, &id)?,
                dashboard: s.dashboard(&id)?,
                user,
            };
            let favorites = favorites::service::exported(s, &id)?;
            let zones = zones::service::exported(s, &id)?;
            let commutes = commutes::service::exported(s, &id)?;
            let access = api_tokens::service::exported(s, &id)?;
            Ok(Export::new(real_now(), holdings, favorites, zones, commutes, access))
        })
        .await?;
    Ok(export)
}

pub async fn delete(app: &App, user: User, password: Option<String>) -> ApiResult<()> {
    confirm(app, &user, password).await?;
    let photos = app
        .store(move |s| {
            let photos = s.delete_user(&user.id)?;
            s.compact()?;
            Ok(photos)
        })
        .await?;
    delete_files(app, photos).await.map_err(ApiError::internal)
}
