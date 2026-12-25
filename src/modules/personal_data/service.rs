//! The copy of a user's data, and their deletion.

use serde::Serialize;

use super::model::Holdings;
use super::response::{Export, Parts};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::database::StoreError;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult};
use crate::modules::accounts::model::User;
use crate::modules::accounts::service::confirm;
use crate::modules::photos::service::{all_of, delete_files};
use crate::modules::{
    admin, api_tokens, boards, commute_alerts, commutes, favorites, organisations, zones,
};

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
                decisions: s.decisions_of(&id)?,
                mails: s.waiting_mails(&id)?,
                user,
            };
            let (commute_rules, commute_alerts) = commute_alerts::service::exported(s, &id)?;
            let parts = Parts {
                commute_rules,
                commute_alerts,
                favorites: favorites::service::exported(s, &id)?,
                zones: zones::service::exported(s, &id)?,
                commutes: commutes::service::exported(s, &id)?,
                api_access: api_tokens::service::exported(s, &id)?,
                boards: boards::service::exported(s, &id)?,
                administration_request: organisations::service::exported(s, &id)?,
                account_decisions: admin::service::exported(s, &id)?,
                admin_actions: admin::service::exported_acts(s, &id)?,
            };
            Ok(Export::new(real_now(), holdings, parts))
        })
        .await?;
    Ok(export)
}

pub async fn delete(
    app: &App,
    client: &Client,
    user: User,
    password: Option<String>,
) -> ApiResult<()> {
    confirm(app, client, &user, password).await?;
    let photos = app
        .store(move |s| {
            let photos = s.delete_user(&user.id)?;
            s.compact_or_warn();
            Ok(photos)
        })
        .await;
    let photos = match photos {
        Err(StoreError::Conflict) => {
            let text = "the service needs one admin: name another one first";
            return Err(ApiError::conflict("last_admin", text));
        }
        done => done?,
    };
    delete_files(app, photos).await.map_err(ApiError::internal)
}
