//! The common form of what the operators publish in real time.

use std::sync::Arc;

use crate::core::geo::Point5;
use crate::core::time::Day;
use crate::timetable::Timetable;
use crate::timetable::days::DayCache;

/// Who a carrier is, as shown to the riders.
#[derive(Debug)]
pub struct Profile {
    /// Beginning of all its ids, and name of its data folder.
    pub id: &'static str,
    pub name: &'static str,
    pub short_name: &'static str,
    pub color: &'static str,
    pub text_color: &'static str,
    pub region: &'static str,
    pub kinds: &'static [&'static str],
    pub website: &'static str,
    pub languages: &'static [&'static str],
    pub capabilities: Capabilities,
    /// Mention that the licence asks for. The date of the dataset is added.
    pub credit: &'static str,
    /// Page of the open data platform that publishes the feeds.
    pub data_url: &'static str,
    pub license: &'static str,
    /// Path of the timetable archive on the platform.
    pub archive_path: &'static str,
}

/// What can be known of a carrier. The code asks for one of these, never for a
/// carrier by name.
#[derive(Clone, Copy, Debug)]
pub struct Capabilities {
    /// The operator says where its vehicles are; otherwise it is estimated.
    pub measured_positions: bool,
    /// It publishes delays, so punctuality can be counted.
    pub delays: bool,
    pub alerts: bool,
    /// Riders can tell how full a vehicle is.
    pub crowding: bool,
    /// Riders can tell which kind of bus it is.
    pub body: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FeedKind {
    Positions,
    TripUpdates,
    WaitingTimes,
    Alerts,
}

impl FeedKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Positions => "positions",
            Self::TripUpdates => "tripUpdates",
            Self::WaitingTimes => "waitingTimes",
            Self::Alerts => "alerts",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FeedSpec {
    pub kind: FeedKind,
    /// Path on the operators' platform.
    pub path: &'static str,
    /// Seconds between two requests, if the quota allows it.
    pub period: u32,
    /// Beginning of the names of the recorded samples: `vehicles` for
    /// `vehicles-00.json`.
    pub samples: &'static str,
    /// Largest answer accepted, decompressed: about three times the usual one, for
    /// the rush hours.
    pub max_bytes: usize,
    /// The feed tells when it was made. Otherwise it is as old as its reception.
    pub dated: bool,
}

/// What a decoder may need besides the feed.
pub struct Context<'a> {
    pub timetable: &'a Timetable,
    pub days: &'a DayCache,
    /// When the feed was received.
    pub now: i64,
}

/// One feed in the common form.
#[derive(Debug)]
pub enum Realtime {
    Positions(Parsed<RawVehicle>),
    TripUpdates(Parsed<RawTripUpdate>),
    WaitingTimes(Parsed<Passage>),
    Alerts(Parsed<Alert>),
}

impl Realtime {
    /// When the feed was made; zero = it does not say.
    pub fn feed_time(&self) -> i64 {
        match self {
            Self::Positions(feed) => feed.feed_time,
            Self::TripUpdates(feed) => feed.feed_time,
            Self::WaitingTimes(feed) => feed.feed_time,
            Self::Alerts(feed) => feed.feed_time,
        }
    }
}

pub enum TicketInfo {
    /// Products and links checked by hand, in a file of `config/`.
    Checked(&'static str),
    /// Only the website that the operator gives in its own data.
    Website(&'static str),
}

/// A vehicle expected at a stop, as the operator announces it.
#[derive(Clone, Debug, PartialEq)]
pub struct Passage {
    pub stop_id: String,
    pub route_id: String,
    pub time: i64,
    /// `false` = the operator repeats its timetable.
    pub measured: bool,
}

/// How a vehicle is linked to a trip of the timetable.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum TripLink {
    /// By the operator, in `trip_id`.
    #[default]
    Published,
    /// By us: `trip_id` is then only a key of ours. Good enough for a destination
    /// and the next stops, never for a delay.
    Guessed(Option<String>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawVehicle {
    pub trip_id: String,
    pub link: TripLink,
    pub route_id: String,
    pub day: Day,
    pub point: Point5,
    pub bearing: Option<u16>,
    pub speed_kmh: Option<u8>,
    pub sequence: Option<u32>,
    pub stopped: bool,
    pub time: i64,
}

#[derive(Debug, Default)]
pub struct Parsed<T> {
    pub feed_time: i64,
    pub items: Vec<T>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
    pub sequence: u32,
    pub delay: i32,
    pub time: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawTripUpdate {
    pub trip_id: String,
    pub day: Day,
    pub cancelled: bool,
    pub observations: Vec<Observation>,
    pub skipped: Vec<u32>,
    /// Stop ids by sequence, for the operators that announce platforms.
    pub stops: Vec<(u32, String)>,
}

/// Delays outside this range come from a wrong trip match upstream.
pub const PLAUSIBLE_DELAY: std::ops::RangeInclusive<i32> = -1_800..=10_800;

/// A text with its languages. Copies share it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Localized(pub Arc<[(String, String)]>);

impl Localized {
    fn find(&self, language: &str) -> Option<&(String, String)> {
        // Some write "nl-BE".
        let is_it = |l: &str| l == language || l.split(['-', '_']).next() == Some(language);
        self.0.iter().find(|(l, _)| is_it(l))
    }

    fn best(&self, language: &str) -> Option<&(String, String)> {
        self.find(language).or_else(|| self.find("fr")).or(self.0.first())
    }

    /// Text in the wanted language, else French, else the first one.
    pub fn get(&self, language: &str) -> &str {
        self.best(language).map_or("", |(_, text)| text)
    }

    /// The language of the text that `get` gives, when the operator tells it.
    pub fn language(&self, wanted: &str) -> Option<String> {
        let (language, _) = self.best(wanted)?;
        let code = language.split(['-', '_']).next().unwrap_or_default();
        let is_code = code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic());
        is_code.then(|| code.to_ascii_lowercase())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Alert {
    pub id: String,
    pub carrier: &'static str,
    /// Start and end; `None` = open. The feed writes the year 2200 for "no known end".
    pub periods: Vec<(Option<i64>, Option<i64>)>,
    pub cause: u32,
    pub effect: u32,
    pub url: Localized,
    pub header: Localized,
    pub description: Localized,
    pub routes: Vec<String>,
    pub stops: Vec<String>,
    pub trips: Vec<String>,
}

/// Longest text and lists of an alert. The longest text has 755 characters, the
/// widest alert 102 lines and stops.
const MAX_TEXT: usize = 4_000;
const MAX_SUBJECTS: usize = 2_000;

impl Localized {
    fn shorten(&mut self) {
        // Counted in bytes first: copies of a text share it as long as it fits.
        if self.0.iter().any(|(_, text)| text.len() > MAX_TEXT) {
            let cut = |text: &str| text.chars().take(MAX_TEXT).collect();
            self.0 = self.0.iter().map(|(l, text)| (l.clone(), cut(text))).collect();
        }
    }
}

impl Alert {
    /// Keeps to what a rider can read, whatever the operator sends.
    pub fn shorten(&mut self) {
        for text in [&mut self.url, &mut self.header, &mut self.description] {
            text.shorten();
        }
        for list in [&mut self.routes, &mut self.stops, &mut self.trips] {
            list.truncate(MAX_SUBJECTS);
        }
    }

    pub fn is_active(&self, now: i64) -> bool {
        self.periods.is_empty()
            || self
                .periods
                .iter()
                .any(|(start, end)| start.is_none_or(|s| s <= now) && end.is_none_or(|e| now < e))
    }

    /// Not active now, but will be.
    pub fn is_upcoming(&self, now: i64) -> bool {
        !self.is_active(now) && self.periods.iter().any(|(start, _)| start.is_some_and(|s| s > now))
    }

    /// Start of the current period.
    pub fn active_since(&self, now: i64) -> Option<i64> {
        self.periods.iter().filter_map(|(start, _)| *start).filter(|&s| s <= now).max()
    }
}
