//! Accounts and their sessions.

use serde::{Deserialize, Serialize};

use crate::core::time::Day;
use crate::modules::mail::model::Language;

/// Accounts younger than this count like riders without an account.
pub const ESTABLISHED_SECONDS: i64 = 7 * 86_400;

/// What an account may do. Being a moderator is something else, and goes with any
/// of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// Most people: the app, and nothing more.
    User,
    /// Screens with the next departures.
    Merchant,
    /// Those, and boards about a network or a depot. Given by an admin only.
    Administration,
    /// Manages the accounts. Given by a command on the server only.
    Admin,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::User, Self::Merchant, Self::Administration, Self::Admin];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Merchant => "merchant",
            Self::Administration => "administration",
            Self::Admin => "admin",
        }
    }

    /// Unknown words are those of a later version: they open nothing.
    pub fn parse(word: &str) -> Self {
        Self::ALL.into_iter().find(|kind| kind.as_str() == word).unwrap_or(Self::User)
    }
}

/// What was done to an account by an admin.
#[derive(Clone, Debug)]
pub struct Act {
    pub at: i64,
    /// Id of an account, or `OPERATOR`.
    pub admin: String,
    pub reason: String,
}

/// What the log says of a wrong password typed in a session of an admin.
pub const REFUSED_PASSWORD: &str = "password:refused";

/// Whoever runs a command on the server.
pub const OPERATOR: &str = "operator";

#[derive(Debug, PartialEq, Eq)]
pub enum Acted {
    Done,
    /// It already was so.
    Same,
    Unknown,
    /// The service would have no admin left.
    LastAdmin,
    /// Another admin: only a command on the server touches one.
    OtherAdmin,
    /// Whoever acts is not an admin any more.
    NotAdmin,
}

#[derive(Clone, Debug)]
pub struct User {
    pub id: String,
    pub email: String,
    pub password: String,
    pub display_name: String,
    pub moderator: bool,
    pub kind: Kind,
    /// Set by an admin. The data stays, and nothing opens.
    pub suspended_at: Option<i64>,
    pub created_at: i64,
    pub terms_version: String,
    pub terms_accepted_at: i64,
    pub gamification: bool,
    /// Reliability of past reports, 0 to 1. Internal: never shown.
    pub trust: f64,
    /// Of the e-mails.
    pub language: Language,
    /// When its owner opened a link sent to the address. `None`: nobody proved it.
    pub verified_at: Option<i64>,
    /// The session of the request that read this account, if it was one.
    pub session: Option<String>,
}

impl User {
    /// Old enough to count as a voice of its own.
    pub fn is_established(&self, now: i64) -> bool {
        now - self.created_at >= ESTABLISHED_SECONDS
    }
}

#[derive(Debug, PartialEq)]
pub enum Rotation {
    /// The old token is spent; the new one belongs to this user.
    Done {
        user_id: String,
        session: String,
    },
    /// The token had already been used: the whole family is revoked.
    Reused,
    Unknown,
}

#[derive(Debug)]
pub struct Activity {
    pub last_active: Day,
    /// Expiry of each open session.
    pub sessions: Vec<i64>,
    /// Last sign-in on each remembered device.
    pub known_devices: Vec<Day>,
}

/// Devices remembered for one account.
pub const MAX_KNOWN_DEVICES: u32 = 10;

/// What a user changes in the account; `None` stays as it is.
#[derive(Default)]
pub struct Changes {
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub gamification: Option<bool>,
    pub language: Option<Language>,
    /// Its hash.
    pub password: Option<String>,
}
