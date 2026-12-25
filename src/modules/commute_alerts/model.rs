//! The switch of a commute, and what was found about its departure of the day.

use serde::{Deserialize, Serialize};

use crate::core::time::{Day, iso_weekday, local_minutes};
use crate::modules::commutes::model::Commute;
use crate::modules::planner::model::Way;

/// Of the notifications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    French,
    Dutch,
    English,
}

impl Language {
    pub fn parse(name: &str) -> Option<Self> {
        [Self::French, Self::Dutch, Self::English].into_iter().find(|l| l.code() == name)
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::French => "fr",
            Self::Dutch => "nl",
            Self::English => "en",
        }
    }
}

/// A commute whose switch is on. Never logged.
#[derive(Clone)]
pub struct AlertRule {
    pub user_id: String,
    pub commute: Commute,
    pub settings: Settings,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// From when the departure is watched.
    pub minutes_before: u16,
    /// Usual time, in minutes since midnight. `None` = the start of the commute.
    pub departure: Option<u16>,
    /// Nothing is sent then. May cross midnight.
    pub quiet: Option<(u16, u16)>,
    /// The names of the stops may be read on a locked screen.
    pub show_places: bool,
    pub language: Language,
}

impl AlertRule {
    /// The commute may have changed since: a time outside of it means its start.
    pub fn departure(&self) -> u16 {
        let window = self.commute.from_minute..self.commute.to_minute;
        self.settings.departure.filter(|m| window.contains(m)).unwrap_or(window.start)
    }

    pub fn includes(&self, day: Day) -> bool {
        self.commute.days >> (iso_weekday(day) - 1) & 1 == 1
    }

    pub fn is_quiet(&self, now: i64) -> bool {
        let minute = local_minutes(now);
        self.settings.quiet.is_some_and(|(from, to)| {
            if from <= to { (from..to).contains(&minute) } else { minute >= from || minute < to }
        })
    }
}

/// What the operator says is not done.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    /// The whole trip is cancelled.
    Trip,
    /// It does not serve the stop where the person gets on.
    Boarding,
    /// Nor the one where they get off.
    Alighting,
}

/// The departure that was watched, and what replaces it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Story {
    pub reason: Reason,
    /// The operator says that it runs after all.
    pub is_restored: bool,
    pub kind: String,
    pub carrier: String,
    pub route_id: String,
    pub line: String,
    pub headsign: String,
    pub trip_id: String,
    /// Service day of the trip, and positions of the two stops in it.
    pub service: Day,
    pub board: u32,
    pub alight: u32,
    pub from: String,
    pub to: String,
    /// `next` was looked for: when it is `None`, there is nothing.
    pub is_searched: bool,
    pub next: Option<Way>,
}

/// One for a commute and a day. It says where someone goes: never logged, and deleted
/// after `KEPT_SECONDS`.
#[derive(Clone)]
pub struct News {
    pub id: String,
    pub user_id: String,
    pub commute_id: String,
    pub day: Day,
    pub leaves: i64,
    pub arrives: i64,
    /// Until when something can still be told about it.
    pub ends: i64,
    /// What was told, see `news`.
    pub said: u8,
    /// What is still to be told, 0 = nothing.
    pub waiting: u8,
    /// Its owner does not want to see it any more.
    pub is_hidden: bool,
    /// Something is to be written.
    pub is_changed: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub story: Story,
}

pub const KEPT_SECONDS: i64 = 48 * 3_600;

/// What a person can expect from their switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watch {
    On,
    /// The carrier says it, but not at the moment.
    Silent,
    /// The carrier never says which trips are cancelled.
    NotPublished,
    /// No direct departure in the coming week.
    NoDirect,
}

/// The coming departure of a commute, described.
#[derive(Clone, Debug, PartialEq)]
pub struct Coming {
    pub leaves: i64,
    pub arrives: i64,
    pub kind: &'static str,
    pub carrier: String,
    pub route_id: String,
    pub line: String,
    pub headsign: String,
}

pub struct RuleState {
    pub rule: AlertRule,
    pub watch: Watch,
    pub next: Option<Coming>,
}

/// An alert with what is known now.
pub struct NewsState {
    pub news: News,
    /// The operator speaks: what is shown is up to date.
    pub is_fresh: bool,
    /// Carriers of the next departure that do not say which trips are cancelled.
    pub unconfirmed: Vec<String>,
}
