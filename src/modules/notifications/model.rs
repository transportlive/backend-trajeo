//! Phones and browsers that receive notifications, and what was sent.

use crate::core::time::Day;

#[derive(Clone)]
pub struct Device {
    /// Of a browser: the address, `#`, and its two keys.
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

/// Something to tell one person, whatever the way.
#[derive(Clone, Debug)]
pub struct Letter {
    pub user_id: String,
    /// Both may be read on a locked screen.
    pub title: String,
    pub body: String,
    /// For the app: what to open.
    pub data: serde_json::Value,
    /// Seconds during which it is of use.
    pub life: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// At least one device was reached, or nothing better can be done.
    Done,
    /// Nothing left, and it can be tried again.
    Unsent,
}
