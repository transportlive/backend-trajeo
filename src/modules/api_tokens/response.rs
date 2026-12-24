//! Tokens as their owner sees them: never the secret, but once.

use serde::Serialize;

use super::model::{ApiToken, DURATIONS, MAX_TOKENS, OPEN, Usage};
use crate::core::time::format_day;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenView {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub expired: bool,
    pub last_used_date: Option<String>,
}

impl TokenView {
    pub fn new(token: ApiToken, now: i64) -> Self {
        Self {
            expired: token.expires_at <= now,
            id: token.id,
            name: token.name,
            prefix: token.prefix,
            created_at: token.created_at,
            expires_at: token.expires_at,
            last_used_date: token.last_used.map(format_day),
        }
    }
}

/// The only answer that holds the token.
#[derive(Serialize)]
pub struct CreatedToken {
    #[serde(flatten)]
    pub view: TokenView,
    pub token: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageView {
    pub today: u32,
    pub per_day: u32,
    pub per_minute: u32,
    /// When the count of the day starts again.
    pub resets_at: i64,
}

#[derive(Serialize)]
pub struct TokenList {
    pub items: Vec<TokenView>,
    pub usage: UsageView,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Endpoint {
    method: &'static str,
    path: &'static str,
    units: u32,
}

/// What the page for developers shows to everyone.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    enabled: bool,
    units_per_minute: u32,
    units_per_day: u32,
    tokens_per_account: i64,
    token_days: [u32; 3],
    endpoints: Vec<Endpoint>,
}

impl Offer {
    pub fn new(units_per_minute: u32, units_per_day: u32) -> Self {
        let endpoint = |&(method, path, units)| Endpoint { method, path, units };
        Self {
            enabled: units_per_day > 0,
            units_per_minute,
            units_per_day,
            tokens_per_account: MAX_TOKENS,
            token_days: DURATIONS,
            endpoints: OPEN.iter().map(endpoint).collect(),
        }
    }
}

#[derive(Serialize)]
struct UsageCopy {
    date: String,
    units: u32,
}

/// For the copy of a user's data.
#[derive(Serialize)]
pub struct AccessCopy {
    tokens: Vec<TokenView>,
    usage: Option<UsageCopy>,
}

impl AccessCopy {
    pub fn new(tokens: Vec<ApiToken>, usage: Option<Usage>, now: i64) -> Self {
        Self {
            tokens: tokens.into_iter().map(|t| TokenView::new(t, now)).collect(),
            usage: usage.map(|u| UsageCopy { date: format_day(u.day), units: u.used }),
        }
    }
}
