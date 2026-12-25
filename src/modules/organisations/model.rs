//! A request, and what becomes of it.

use serde::{Deserialize, Serialize};

/// Requests that may wait at the same time, for everybody.
pub const MOST_WAITING: u32 = 200;
/// How old an account must be before it asks. Accounts are free to make: many of them at
/// once would fill the list.
pub const ACCOUNT_AGE: i64 = 3 * 86_400;
/// How long a request stays once it is of no use: refused, never answered, or of an
/// account that is not an administration any more.
pub const DAYS_KEPT: i64 = 180;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    New,
    Accepted,
    Refused,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Accepted => "accepted",
            Self::Refused => "refused",
        }
    }

    pub fn parse(word: &str) -> Self {
        [Self::Accepted, Self::Refused]
            .into_iter()
            .find(|s| s.as_str() == word)
            .unwrap_or(Self::New)
    }
}

/// What the person writes, checked.
#[derive(Clone, Debug)]
pub struct Draft {
    pub organisation: String,
    /// Of the person, in the organisation.
    pub position: String,
    /// Professional address. Nothing proves that it is theirs.
    pub email: String,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct Request {
    /// Another one for each request that is sent.
    pub id: String,
    pub user_id: String,
    pub draft: Draft,
    pub created_at: i64,
    pub state: State,
    pub decided_at: Option<i64>,
    /// What the admin wrote to the person.
    pub answer: String,
}

/// For an admin: with the account that asks.
#[derive(Debug)]
pub struct Asked {
    pub request: Request,
    pub display_name: String,
    pub account_email: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Sent {
    Done,
    /// This kind of account has nothing to ask, or an answer is still to come.
    Refused,
    /// Too many others wait.
    Full,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decided {
    Done,
    /// Nothing waits for an answer.
    Unknown,
    /// The person sent another one since.
    Changed,
    /// Whoever answers is not an admin any more.
    NotAdmin,
}
