//! What the modules hold about one user, besides what they describe themselves.

use crate::modules::accounts::model::{Activity, User};
use crate::modules::mail::model::Pending;
use crate::modules::moderation::model::Decision;
use crate::modules::notifications::model::{Device, SentNotification};
use crate::modules::photos::model::Photo;
use crate::modules::reports::model::{Progress, Report};

pub struct Holdings {
    pub user: User,
    pub activity: Activity,
    pub devices: Vec<Device>,
    pub notifications: Vec<SentNotification>,
    pub progress: Progress,
    pub reports: Vec<Report>,
    /// Days on which another rider confirmed a report.
    pub confirmations: Vec<i32>,
    pub photos: Vec<Photo>,
    /// As it was saved.
    pub dashboard: Option<String>,
    /// What a moderator decided.
    pub decisions: Vec<Decision>,
    /// E-mails that have not left yet.
    pub mails: Vec<Pending>,
}
