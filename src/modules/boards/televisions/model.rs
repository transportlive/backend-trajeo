//! A television, and the rules of its two secrets.

use crate::core::time::Day;
use crate::modules::accounts::model::Kind;

/// Of the secret that a television keeps while it shows a code. It never leaves it, and
/// opens nothing but the next one.
pub const WAITING_PREFIX: &str = "tvw_";
/// Of the secret with which it shows its board.
pub const PREFIX: &str = "tvd_";

/// How long a code is good for.
pub const CODE_SECONDS: i64 = 600;
/// A television that was connected and never came for its secret: switched off at once.
pub const UNCLAIMED_SECONDS: i64 = 86_400;

/// How many televisions an account may have, all its boards together.
pub fn most_televisions(kind: Kind) -> u32 {
    match kind {
        Kind::Merchant => 10,
        Kind::Administration => 60,
        Kind::User | Kind::Admin => 0,
    }
}

#[derive(Clone, Debug)]
pub struct Television {
    pub id: String,
    pub board_id: String,
    pub name: String,
    pub created_at: i64,
    /// A day, not a time. `None`: it never showed its board.
    pub used: Option<Day>,
}

/// The one that asks for its board.
#[derive(Debug)]
pub struct Asking {
    pub id: String,
    pub used: Option<Day>,
    /// How many televisions of the account are older.
    pub older: u32,
}
