//! An account and a session as their owner sees them.

use serde::Serialize;
use serde_json::{Value, json};

use super::credentials::ACCESS_SECONDS;
use super::model::User;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    id: String,
    email: String,
    display_name: String,
    role: &'static str,
    created_at: i64,
    terms_version: String,
    gamification: bool,
}

impl From<&User> for UserView {
    fn from(user: &User) -> Self {
        Self {
            id: user.id.clone(),
            email: user.email.clone(),
            display_name: user.display_name.clone(),
            role: if user.moderator { "moderator" } else { "user" },
            created_at: user.created_at,
            terms_version: user.terms_version.clone(),
            gamification: user.gamification,
        }
    }
}

pub fn session(user: &User, access: &str, refresh: &str) -> Value {
    json!({
        "accessToken": access,
        "refreshToken": refresh,
        "expiresIn": ACCESS_SECONDS,
        "user": UserView::from(user),
    })
}
