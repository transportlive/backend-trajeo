//! What a television, then its owner, receives.

use serde::Serialize;

use super::codes::Found;
use super::model::{CODE_SECONDS, Television};
use crate::core::time::format_day;

/// For the television that asked, once.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    /// To show.
    pub code: String,
    /// Never to show: it alone receives what the code opens.
    pub secret: String,
    pub expires_in: i64,
}

impl Opened {
    pub fn new(code: String, secret: String) -> Self {
        Self { code, secret, expires_in: CODE_SECONDS }
    }
}

/// While nobody typed the code, `secret` is null.
#[derive(Serialize)]
pub struct Awaited {
    pub secret: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundView {
    /// As the television shows it.
    code: String,
    waiting_since: i64,
    same_network: bool,
}

impl FoundView {
    pub fn new(code: String, found: &Found) -> Self {
        Self { code, waiting_since: found.since, same_network: found.is_near }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelevisionView {
    id: String,
    name: String,
    created_at: i64,
    last_used_date: Option<String>,
    /// It asked for the board less than a minute ago.
    on: bool,
}

impl TelevisionView {
    pub fn new(television: Television, on: bool) -> Self {
        Self {
            id: television.id,
            name: television.name,
            created_at: television.created_at,
            last_used_date: television.used.map(format_day),
            on,
        }
    }
}
