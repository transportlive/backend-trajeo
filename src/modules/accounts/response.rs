//! An account and a session as their owner sees them.

use serde::Serialize;

use super::credentials::ACCESS_SECONDS;
use super::model::{Kind, User};
use crate::modules::mail::model::Language;
use crate::modules::mail::service::shown_address;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    id: String,
    /// Empty when its owner took it back: the account needs another one.
    email: String,
    email_verified: bool,
    language: Language,
    display_name: String,
    /// Being a moderator goes with any kind.
    role: &'static str,
    kind: Kind,
    created_at: i64,
    terms_version: String,
    gamification: bool,
}

impl From<&User> for UserView {
    fn from(user: &User) -> Self {
        Self {
            id: user.id.clone(),
            email: shown_address(&user.email).to_owned(),
            email_verified: user.verified_at.is_some(),
            language: user.language,
            display_name: user.display_name.clone(),
            role: if user.moderator { "moderator" } else { "user" },
            kind: user.kind,
            created_at: user.created_at,
            terms_version: user.terms_version.clone(),
            gamification: user.gamification,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    access_token: String,
    refresh_token: String,
    expires_in: i64,
    user: UserView,
}

impl Session {
    pub fn new(user: &User, access: String, refresh: &str) -> Self {
        Self {
            access_token: access,
            refresh_token: refresh.to_owned(),
            expires_in: ACCESS_SECONDS,
            user: UserView::from(user),
        }
    }
}

#[derive(Serialize)]
pub struct UpdatedUser {
    #[serde(flatten)]
    pub user: UserView,
    /// After a change of password.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<Session>,
}
