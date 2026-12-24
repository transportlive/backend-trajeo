//! Circles saved by a user.

/// A circle saved by a user. It may be their home: never logged.
#[derive(Clone, PartialEq)]
pub struct Zone {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub radius: u32,
}

pub const MAX_ZONES: u32 = 10;
