//! What a link may do.

use serde::Serialize;

#[derive(Serialize)]
pub struct LinkView {
    /// `password`: choose a new one. `address`: only take the address back.
    pub gives: &'static str,
}

impl LinkView {
    pub fn new(is_theirs: bool) -> Self {
        Self { gives: if is_theirs { "password" } else { "address" } }
    }
}
