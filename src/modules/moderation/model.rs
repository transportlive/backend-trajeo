//! The photos and notices belong to `photos`: here, what was decided about them.

/// An entry of the log, for the copy of the data of a moderator.
pub struct Decision {
    pub at: i64,
    pub subject: String,
    pub decision: String,
    pub reason: String,
}
