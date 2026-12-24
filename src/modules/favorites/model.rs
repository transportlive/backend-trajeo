//! What a user follows.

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

pub const MAX_FAVORITES: u32 = 100;
