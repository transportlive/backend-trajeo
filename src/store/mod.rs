//! User data behind a repository trait, so that SQLite can be replaced by
//! PostgreSQL when a second API instance is needed.

pub mod sqlite;

use std::io::Write;

use serde::Serialize;

use crate::time::Day;

#[derive(Debug)]
pub enum StoreError {
    Conflict,
    Other(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for StoreError {
    fn from(error: E) -> Self {
        Self::Other(error.into())
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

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
        now - self.created_at >= crate::votes::ESTABLISHED_SECONDS
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FavoriteKind {
    Route,
    Stop,
}

impl FavoriteKind {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "route" => Some(Self::Route),
            "stop" => Some(Self::Stop),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Route => "route",
            Self::Stop => "stop",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Favorite {
    pub user_id: String,
    pub kind: FavoriteKind,
    pub id: String,
    pub alerts: bool,
    pub delay_minutes: Option<u16>,
    /// Bit 0 = Monday.
    pub days: u8,
    pub from_minute: Option<u16>,
    pub to_minute: Option<u16>,
    pub created_at: i64,
}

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

#[derive(Clone, Debug)]
pub struct Report {
    pub user_id: String,
    pub trip_id: String,
    pub day: Day,
    pub level: u8,
    pub at: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub points: i64,
    /// Own reports confirmed by someone else.
    pub confirmed: i64,
    /// Reports of others that this user confirmed.
    pub seconded: i64,
    /// Confirmed "seats available" reports.
    pub seats: i64,
    /// All settled reports. Counted by the store when it settles them.
    pub reports: i64,
}

/// A circle saved by a user. It may be their home: never logged.
#[derive(Clone, PartialEq)]
pub struct Zone {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub radius: u32,
}

/// A usual way of a user. Never logged.
#[derive(Clone, PartialEq)]
pub struct Commute {
    pub id: String,
    pub name: String,
    pub from_stop: String,
    pub to_stop: String,
    /// Empty = every line.
    pub routes: Vec<String>,
    /// Bit 0 = Monday.
    pub days: u8,
    pub from_minute: u16,
    pub to_minute: u16,
}

pub const MAX_ZONES: u32 = 10;
pub const MAX_COMMUTES: u32 = 5;

/// What the morning settlement changes for one user.
#[derive(Clone, Debug, PartialEq)]
pub struct Credit {
    pub user_id: String,
    pub gain: Progress,
    pub trust_change: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PhotoStatus {
    Pending,
    Approved,
    Rejected,
    Removed,
}

impl PhotoStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Removed => "removed",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "approved" => Self::Approved,
            "rejected" => Self::Rejected,
            "removed" => Self::Removed,
            _ => Self::Pending,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Photo {
    pub id: String,
    pub user_id: String,
    pub credit: String,
    pub route_id: String,
    pub vehicle_model: Option<String>,
    pub status: PhotoStatus,
    pub reason: Option<String>,
    pub license_version: String,
    pub license_accepted_at: i64,
    pub open_data: bool,
    pub created_at: i64,
}

#[derive(Default)]
pub struct PhotoFilter<'a> {
    pub user_id: Option<&'a str>,
    pub status: Option<PhotoStatus>,
    pub route_id: Option<&'a str>,
    pub vehicle_model: Option<&'a str>,
    pub created_before: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub id: String,
    pub photo_id: String,
    pub reason: String,
    pub explanation: String,
    pub contact_name: Option<String>,
    pub contact_email: Option<String>,
    pub received_at: i64,
    pub decision: Option<String>,
    pub decision_reason: Option<String>,
    pub decided_at: Option<i64>,
    pub urgent: bool,
    pub network: Option<Vec<u8>>,
}

/// An open notice in the moderation queue.
pub struct QueuedNotice {
    pub notice: Notice,
    /// Open notices about the same photo, this one included.
    pub about_photo: u32,
}

/// Open notices about one photo that one network can send.
pub const NOTICES_PER_NETWORK: u32 = 3;
/// Open notices about one photo shown in the queue, so that a flood about one
/// photo does not hide the others.
pub const NOTICES_SHOWN: u32 = 3;
/// Photos of one account waiting for a decision.
pub const MAX_PENDING_PHOTOS: u32 = 20;
/// Devices remembered for one account.
pub const MAX_KNOWN_DEVICES: u32 = 10;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PunctualityKey {
    pub month: String,
    pub route_id: String,
    pub stop_id: String,
    pub hour: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Punctuality {
    pub passages: i64,
    pub delay_sum: i64,
    pub on_time: i64,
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

/// All calls block: use them from `spawn_blocking`.
pub trait Store: Send + Sync {
    fn create_user(&self, user: &User, today: Day) -> Result<()>;
    fn user_by_email(&self, email: &str) -> Result<Option<User>>;
    fn user(&self, id: &str) -> Result<Option<User>>;
    /// The user, if this session of theirs is still open.
    fn session_user(&self, id: &str, session: &str, now: i64) -> Result<Option<User>>;
    fn update_user(&self, id: &str, display_name: &str, gamification: bool) -> Result<()>;
    /// Also ends every session.
    fn set_password(&self, id: &str, password: &str) -> Result<()>;
    /// `Conflict` when another account has this address.
    fn set_email(&self, id: &str, email: &str) -> Result<()>;
    fn is_known_device(&self, user_id: &str, hash: &[u8]) -> Result<bool>;
    fn remember_device(&self, user_id: &str, hash: &[u8], today: Day) -> Result<()>;
    fn set_moderator(&self, id: &str, moderator: bool) -> Result<bool>;
    /// Returns the ids of the photos whose files must be deleted.
    fn delete_user(&self, id: &str) -> Result<Vec<String>>;
    fn inactive_users(&self, before: Day) -> Result<Vec<String>>;

    /// Opens a session; the user is then active on that day.
    fn add_refresh_token(
        &self,
        hash: &[u8],
        user_id: &str,
        family: &str,
        expires_at: i64,
        now: i64,
    ) -> Result<()>;
    fn rotate_refresh_token(
        &self,
        old: &[u8],
        new: &[u8],
        expires_at: i64,
        now: i64,
    ) -> Result<Rotation>;
    fn revoke_session(&self, hash: &[u8]) -> Result<()>;

    /// What the service keeps about a user besides what the user entered.
    fn activity(&self, user_id: &str) -> Result<Activity>;

    fn favorites(&self, user_id: &str) -> Result<Vec<Favorite>>;
    fn put_favorite(&self, favorite: &Favorite) -> Result<()>;
    fn delete_favorite(&self, user_id: &str, kind: FavoriteKind, id: &str) -> Result<bool>;
    /// Favourites that ask for notifications and whose user has a device.
    fn notifying_favorites(&self) -> Result<Vec<Favorite>>;

    fn zones(&self, user_id: &str) -> Result<Vec<Zone>>;
    /// `false` when the user already has `MAX_ZONES`.
    fn add_zone(&self, user_id: &str, zone: &Zone, now: i64) -> Result<bool>;
    /// These four return `false` when this user has no such item.
    fn update_zone(&self, user_id: &str, zone: &Zone) -> Result<bool>;
    fn delete_zone(&self, user_id: &str, id: &str) -> Result<bool>;
    fn update_commute(&self, user_id: &str, commute: &Commute) -> Result<bool>;
    fn delete_commute(&self, user_id: &str, id: &str) -> Result<bool>;
    fn commutes(&self, user_id: &str) -> Result<Vec<Commute>>;
    /// `false` when the user already has `MAX_COMMUTES`.
    fn add_commute(&self, user_id: &str, commute: &Commute, now: i64) -> Result<bool>;
    /// The saved list of widgets, in JSON.
    fn dashboard(&self, user_id: &str) -> Result<Option<String>>;
    fn put_dashboard(&self, user_id: &str, widgets: &str) -> Result<()>;

    fn devices(&self, user_id: &str) -> Result<Vec<Device>>;
    fn put_device(&self, user_id: &str, device: &Device) -> Result<()>;
    /// `user_id` = `None` when the push service says the token is dead.
    fn delete_device(&self, user_id: Option<&str>, push_token: &str) -> Result<bool>;
    /// Checks the repeat rules and records the sending. `false` = do not send.
    fn claim_notification(&self, sending: &Sending) -> Result<bool>;
    /// Forgets a claim whose message could not leave, so that it is tried again.
    fn release_notification(&self, user_id: &str, key: &str) -> Result<()>;

    fn put_report(&self, report: &Report) -> Result<()>;
    fn reports_before(&self, day: Day) -> Result<Vec<Report>>;
    fn reports_of(&self, user_id: &str) -> Result<Vec<Report>>;
    fn recent_confirmations(&self) -> Result<Vec<(String, String)>>;
    /// Applies the credits and deletes the settled reports in one transaction.
    fn settle(&self, credits: &[Credit], pairs: &[(String, String)], before: Day) -> Result<()>;
    fn progress(&self, user_id: &str) -> Result<Progress>;

    /// `false` when the author already has too many photos waiting.
    fn add_photo(&self, photo: &Photo) -> Result<bool>;
    fn pending_photos(&self, user_id: &str) -> Result<u32>;
    fn photo_ids(&self) -> Result<Vec<String>>;
    fn photo(&self, id: &str) -> Result<Option<Photo>>;
    fn photos(&self, filter: &PhotoFilter, offset: u32, limit: u32) -> Result<Vec<Photo>>;
    fn delete_photo(&self, id: &str) -> Result<()>;
    /// Sets the status and writes the moderation log. `false` when the photo
    /// was not in the `from` status.
    fn decide_photo(
        &self,
        id: &str,
        from: PhotoStatus,
        to: PhotoStatus,
        reason: &str,
        moderator: &str,
        now: i64,
    ) -> Result<bool>;

    /// `false` when this network already has enough open notices on this photo.
    fn add_notice(&self, notice: &Notice) -> Result<bool>;
    fn notice(&self, id: &str) -> Result<Option<Notice>>;
    /// Urgent ones first, then the oldest.
    fn open_notices(&self, offset: u32, limit: u32) -> Result<Vec<QueuedNotice>>;
    /// Decides a notice, and with `whole_photo` the other open ones about the
    /// same photo. `false` when it was already decided.
    fn decide_notice(
        &self,
        id: &str,
        decision: &str,
        reason: &str,
        moderator: &str,
        now: i64,
        whole_photo: bool,
    ) -> Result<bool>;

    fn add_punctuality(&self, rows: &[(PunctualityKey, Punctuality)]) -> Result<()>;
    fn punctuality_months(&self) -> Result<Vec<String>>;
    /// Writes a month as CSV, without the cells below `minimum` passages.
    fn export_punctuality(&self, month: &str, minimum: i64, out: &mut dyn Write) -> Result<u64>;

    /// Removes what is past its retention period. Returns the ids of deleted
    /// photos, whose files must go too.
    fn purge(&self, now: i64, today: Day) -> Result<Vec<String>>;
    /// Makes deletions final on the disk.
    fn compact(&self) -> Result<()>;
}
