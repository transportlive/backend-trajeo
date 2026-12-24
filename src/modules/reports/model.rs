//! Reports of riders and what they earn.

use crate::core::time::Day;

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

/// What the morning settlement changes for one user.
#[derive(Clone, Debug, PartialEq)]
pub struct Credit {
    pub user_id: String,
    pub gain: Progress,
    pub trust_change: f64,
}
