//! What an admin asks for.

use serde::Deserialize;

use super::model::Search;
use crate::core::http::extract::page_bounds;
use crate::core::http::{ApiError, ApiResult};
use crate::core::text::is_deceptive;
use crate::modules::accounts::model::Kind;

const REASON: usize = 500;
const MAX_DAYS: i32 = 90;

/// In a body, not in the address: a search holds the address of a person.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchBody {
    query: Option<String>,
    kind: Option<Kind>,
    suspended: Option<bool>,
    cursor: Option<String>,
    limit: Option<u32>,
}

impl SearchBody {
    pub fn check(self) -> ApiResult<(Search, (u32, u32))> {
        let id = self.query.as_deref().unwrap_or_default().trim().to_owned();
        if id.len() > 254 {
            return Err(ApiError::bad_request("query is too long"));
        }
        let bounds = page_bounds(self.cursor.as_deref(), self.limit)?;
        Ok((
            Search { text: id.to_lowercase(), id, kind: self.kind, is_suspended: self.suspended },
            bounds,
        ))
    }
}

/// The kinds that an admin gives. There is no word for the last one: an admin is
/// made on the server only.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GivenKind {
    User,
    Merchant,
    Administration,
}

impl From<GivenKind> for Kind {
    fn from(kind: GivenKind) -> Self {
        match kind {
            GivenKind::User => Self::User,
            GivenKind::Merchant => Self::Merchant,
            GivenKind::Administration => Self::Administration,
        }
    }
}

/// Why, and the password of the admin: a stolen session is not enough to take
/// something away from somebody.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActBody {
    reason: String,
    pub current_password: Option<String>,
}

impl ActBody {
    pub fn check(self) -> ApiResult<(String, Option<String>)> {
        Ok((reason(&self.reason)?, self.current_password))
    }
}

/// The password alone, for what needs no reason.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Confirmation {
    pub current_password: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KindBody {
    pub kind: GivenKind,
    #[serde(flatten)]
    pub act: ActBody,
}

fn reason(text: &str) -> ApiResult<String> {
    let clean = text.replace(is_deceptive, " ").trim().to_owned();
    let is_valid = (1..=REASON).contains(&clean.chars().count());
    is_valid.then_some(clean).ok_or_else(|| {
        ApiError::invalid("invalid_field", format!("reason: 1 to {REASON} characters"))
    })
}

#[derive(Deserialize)]
pub struct DaysQuery {
    days: Option<i32>,
}

impl DaysQuery {
    pub fn check(&self) -> ApiResult<i32> {
        let days = self.days.unwrap_or(30);
        let is_valid = (1..=MAX_DAYS).contains(&days);
        is_valid.then_some(days).ok_or_else(|| ApiError::bad_request("days must be 1 to 90"))
    }
}
