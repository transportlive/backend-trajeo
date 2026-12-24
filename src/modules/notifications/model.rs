//! Phones that receive notifications, and what was sent.

use crate::core::time::Day;

#[derive(Clone)]
pub struct Device {
    pub push_token: String,
    pub platform: String,
}

impl std::fmt::Debug for Device {
    /// Whoever knows a push token can attach the phone to another account.
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Device").field("platform", &self.platform).finish_non_exhaustive()
    }
}

/// A notification about to be sent, with what is needed to avoid repeats.
pub struct Sending<'a> {
    pub user_id: &'a str,
    /// Trip and reason, or alert.
    pub key: &'a str,
    /// Line or stop, for the daily limit.
    pub subject: &'a str,
    pub day: Day,
    /// Delay in minutes, 0 when it does not apply.
    pub delay: i64,
}

/// A repeat is sent only when the delay grew by this many minutes.
pub const DELAY_STEP: i64 = 5;

pub const MAX_PER_SUBJECT_AND_DAY: i64 = 4;

#[derive(Debug)]
pub struct SentNotification {
    pub key: String,
    pub subject: String,
    pub day: Day,
    pub delay: i64,
}

/// Phones of one account.
pub const MAX_DEVICES: u32 = 10;
