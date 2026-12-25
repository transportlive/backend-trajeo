//! What a link opens.

use crate::modules::accounts::model::User;

/// The account of a link for a new password.
#[derive(Debug)]
pub struct Opened {
    pub user: User,
    /// Is whoever holds the link surely the person who made the account? Yes when the
    /// address was proved before, or when this device signed in to it.
    ///
    /// Otherwise somebody else may have signed up with this address: the link then takes
    /// the address back, and never opens the account.
    pub is_theirs: bool,
}

/// What became of the first use of a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    Done,
    /// Another page opened it before.
    Elsewhere,
    Unknown,
}
