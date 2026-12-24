//! Accounts and their sessions.

use crate::core::time::Day;
use crate::modules::notifications::model::SentNotification;

#[derive(Clone, Debug)]
pub struct User {
    pub id: String,
    pub email: String,
    pub password: String,
    pub display_name: String,
    pub moderator: bool,
    pub created_at: i64,
    pub terms_version: String,
    pub terms_accepted_at: i64,
    pub gamification: bool,
    /// Reliability of past reports, 0 to 1. Internal: never shown.
    pub trust: f64,
}

impl User {
    /// Old enough to count as a voice of its own.
    pub fn is_established(&self, now: i64) -> bool {
        now - self.created_at >= crate::modules::reports::votes::ESTABLISHED_SECONDS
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
    pub notifications: Vec<SentNotification>,
    /// Days on which another rider confirmed a report.
    pub confirmations: Vec<Day>,
    /// Last sign-in on each remembered device.
    pub known_devices: Vec<Day>,
}

/// Devices remembered for one account.
pub const MAX_KNOWN_DEVICES: u32 = 10;
