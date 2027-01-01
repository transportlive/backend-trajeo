//! What a board shows. Only places, lines and figures of the network: never one
//! vehicle, and nothing about who drives it.

use serde::{Deserialize, Serialize};

use super::televisions::model::{Asking, Television, most_televisions};
use crate::core::time::Day;
use crate::modules::accounts::model::Kind;

/// Makes the secret of a display link easy to recognise.
pub const PREFIX: &str = "dsp_";
/// The prefix, then 32 random bytes in URL-safe base64.
pub const LENGTH: usize = PREFIX.len() + 43;
/// A link that no screen has used for this long is removed.
pub const UNUSED_DAYS: Day = 365;

pub const MAX_STOPS: usize = 8;
pub const MAX_LINES: usize = 60;
/// Departures sent; a screen shows as many as it has room for.
pub const DEPARTURES: usize = 20;
/// Around a place, only so many platforms: the nearest.
pub const MAX_PLATFORMS: usize = 40;
/// Nobody walks further to a stop because of a screen.
pub const MAX_WALK: f64 = 1_000.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "type")]
pub enum Content {
    /// The next departures, for the customers of a shop.
    Departures {
        place: Place,
        /// Empty: every line there.
        #[serde(default)]
        route_ids: Vec<String>,
        #[serde(default)]
        kinds: Vec<String>,
        #[serde(default)]
        theme: Theme,
        #[serde(default)]
        language: Language,
    },
    /// The state of a network, of some lines or of a depot.
    Watch {
        #[serde(default)]
        carriers: Vec<String>,
        #[serde(default)]
        route_ids: Vec<String>,
        /// Where the next departures are shown.
        #[serde(default)]
        stop_ids: Vec<String>,
        #[serde(default)]
        area: Option<Area>,
        widgets: Vec<Widget>,
        #[serde(default)]
        theme: Theme,
        #[serde(default)]
        language: Language,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "type")]
pub enum Place {
    Stops { stop_ids: Vec<String> },
    Area(Area),
}

/// A depot is one of these: the open data of the operators do not tell which lines
/// or vehicles belong to a depot, so the person names a place and picks the lines.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Area {
    #[serde(default)]
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub radius_meters: f64,
}

/// `Auto` follows the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    Auto,
    Light,
    Dark,
}

/// Of the screen, whatever that of its owner. `Turns`: one after the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    #[default]
    Fr,
    Nl,
    En,
    Turns,
}

impl Language {
    /// The languages that the screen shows.
    pub fn shown(self) -> &'static [&'static str] {
        match self {
            Self::Fr => &["fr"],
            Self::Nl => &["nl"],
            Self::En => &["en"],
            Self::Turns => &["fr", "nl", "en"],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Widget {
    Vehicles,
    Delays,
    Cancelled,
    Detours,
    Alerts,
    Departures,
    Punctuality,
}

impl Widget {
    pub const COUNT: usize = 7;
}

impl Content {
    /// May this kind of account have this board?
    pub fn is_for(&self, kind: Kind) -> bool {
        match kind {
            Kind::Administration => true,
            Kind::Merchant => matches!(self, Self::Departures { .. }),
            Kind::User | Kind::Admin => false,
        }
    }

    /// The question alone: boards that only look different share their answer.
    pub fn question(&self) -> Self {
        let mut question = self.clone();
        match &mut question {
            Self::Departures { theme, language, .. } => {
                (*theme, *language) = (Theme::Auto, Language::Fr);
            }
            Self::Watch { theme, language, widgets, .. } => {
                *theme = Theme::Auto;
                // Only the operators write in several languages.
                if !widgets.contains(&Widget::Alerts) {
                    *language = Language::Fr;
                }
            }
        }
        question
    }
}

/// How many boards an account may have.
pub fn most_boards(kind: Kind) -> u32 {
    match kind {
        Kind::Merchant => 5,
        Kind::Administration => 20,
        Kind::User | Kind::Admin => 0,
    }
}

#[derive(Clone, Debug)]
pub struct Board {
    pub id: String,
    pub name: String,
    pub content: Content,
    pub created_at: i64,
    pub updated_at: i64,
    /// When its display link was made, if there is one.
    pub link_created_at: Option<i64>,
    pub link_used: Option<Day>,
    /// Those connected with a code.
    pub televisions: Vec<Television>,
}

/// A board found by the secret of its link, or of a television.
#[derive(Debug)]
pub struct Displayed {
    pub board: Board,
    pub owner: String,
    pub owner_kind: Kind,
    /// How many boards of the account are older.
    pub older: u32,
    /// The one that asks. `None`: a screen with the link.
    pub television: Option<Asking>,
}

impl Displayed {
    /// An account that lost its kind keeps its boards, but only shows what the new one
    /// allows: the oldest ones.
    pub fn is_allowed(&self) -> bool {
        let is_among = |tv: &Asking| tv.older < most_televisions(self.owner_kind);
        self.board.content.is_for(self.owner_kind)
            && self.older < most_boards(self.owner_kind)
            && self.television.as_ref().is_none_or(is_among)
    }
}
