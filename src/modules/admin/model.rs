//! Accounts as an admin sees them, the log, and totals.

use crate::core::time::Day;
use crate::modules::accounts::model::Kind;

/// The totals of a day stay for two years: long enough to compare two of them.
pub const USAGE_DAYS: Day = 731;
pub const LOG_DAYS: i64 = 365;

/// Nothing else about a person leaves the database for an admin.
#[derive(Debug)]
pub struct Account {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub kind: Kind,
    pub moderator: bool,
    pub created_at: i64,
    pub suspended_at: Option<i64>,
    /// How many, not which.
    pub boards: u32,
}

#[derive(Default)]
pub struct Search {
    /// Part of an address or of a name, in lower case. Empty: everybody.
    pub text: String,
    /// The same as it was typed: it may be the id of an account.
    pub id: String,
    pub kind: Option<Kind>,
    pub is_suspended: Option<bool>,
}

#[derive(Debug)]
pub struct Entry {
    pub at: i64,
    /// Id of an account, or `operator`.
    pub admin: String,
    /// The one he had then. `None` for an old line whose account is gone.
    pub admin_name: Option<String>,
    /// Empty for what is about no account in particular.
    pub account: String,
    pub account_name: Option<String>,
    pub action: String,
    pub reason: String,
}

/// Counted at the moment of the question.
#[derive(Default)]
pub struct Totals {
    pub kinds: Vec<(Kind, u32)>,
    pub suspended: u32,
    pub moderators: u32,
    pub waiting_requests: u32,
    pub boards: u32,
    /// Boards that a screen can show without a session.
    pub links: u32,
    pub api_tokens: u32,
    pub televisions: u32,
}

/// Names of the totals of a day. The first two are counted by the database itself.
pub const NEW_ACCOUNTS: &str = "new_accounts";
pub const ACTIVE_ACCOUNTS: &str = "active_accounts";
pub const REQUESTS: &str = "requests";
pub const ERRORS: &str = "errors";
/// The most that were seen at the same time.
pub const MOST_LIVE: &str = "most_live";
pub const MOST_DISPLAYS: &str = "most_displays";

pub struct Total {
    pub day: Day,
    pub name: String,
    pub value: i64,
}

/// To add to the totals of a day.
pub struct Counted {
    pub requests: u64,
    pub errors: u64,
    pub live: usize,
    pub displays: usize,
}
