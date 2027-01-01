//! Bodies of the account endpoints, and what is accepted in them.

use serde::Deserialize;

use super::model::Kind;
use super::passwords::is_common;
use crate::core::http::{ApiError, ApiResult};
use crate::core::text::is_deceptive;
use crate::modules::mail::model::Language;

/// The kinds that a person may choose alone. The others are not even words here:
/// a request that asks for them is refused.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OwnKind {
    #[default]
    User,
    Merchant,
}

impl From<OwnKind> for Kind {
    fn from(kind: OwnKind) -> Self {
        match kind {
            OwnKind::User => Self::User,
            OwnKind::Merchant => Self::Merchant,
        }
    }
}

#[derive(Deserialize)]
pub struct KindBody {
    pub kind: OwnKind,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Registration {
    #[serde(default)]
    pub kind: OwnKind,
    pub email: String,
    pub password: String,
    pub display_name: String,
    pub birth_date: String,
    pub terms_version: String,
    #[serde(default)]
    pub language: Language,
}

#[derive(Deserialize)]
pub struct Credentials {
    pub email: String,
    pub password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshBody {
    pub refresh_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserPatch {
    pub display_name: Option<String>,
    pub gamification: Option<bool>,
    pub language: Option<Language>,
    pub email: Option<String>,
    pub current_password: Option<String>,
    pub new_password: Option<String>,
}

pub fn clean_email(text: &str) -> Option<String> {
    let email = text.trim().to_lowercase();
    let (local, domain) = email.split_once('@')?;
    let valid = email.len() <= 254
        && !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
        && !email.chars().any(|c| c.is_whitespace() || is_deceptive(c));
    valid.then_some(email)
}

pub fn clean_name(text: &str) -> ApiResult<String> {
    let name = text.trim();
    let length = name.chars().count();
    if (2..=30).contains(&length) && !name.contains(is_deceptive) {
        Ok(name.to_owned())
    } else {
        Err(ApiError::bad_request("displayName must have 2 to 30 visible characters"))
    }
}

/// Length is what counts (NIST SP 800-63B); the upper bound limits the work.
pub fn check_password(password: &str, email: &str) -> ApiResult<()> {
    let length = password.chars().count();
    let repeated = password.chars().all(|c| password.starts_with(c));
    let lower = password.to_lowercase();
    let own_name = email.split('@').any(|part| part == lower) || lower == email;
    if !(10..=128).contains(&length) || repeated || own_name || is_common(password) {
        return Err(ApiError::invalid(
            "weak_password",
            "the password must have 10 to 128 characters and not be a common one",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails() {
        assert_eq!(clean_email(" A@Example.org ").as_deref(), Some("a@example.org"));
        for bad in ["a", "@b.c", "a@b", "a@.c", "a b@c.d", "a@b@c.d", "a@b.c.", "a\u{202e}@b.c"] {
            assert!(clean_email(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn password_rules() {
        assert!(check_password("a long sentence", "a@b.c").is_ok());
        for bad in ["short", "aaaaaaaaaaaa", "someone@b.org", "password123", &"x1".repeat(100)] {
            assert!(check_password(bad, "someone@b.org").is_err(), "{bad}");
        }
    }
}
