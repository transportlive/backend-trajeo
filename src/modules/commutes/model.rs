//! Usual ways of a user.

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

pub const MAX_COMMUTES: u32 = 5;
