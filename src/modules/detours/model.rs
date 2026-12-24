//! What a detour is, and what is given to the detector.

use std::collections::HashMap;
use std::sync::Arc;

use crate::carriers::model::Alert;
use crate::core::geo::Point5;
use crate::core::time::Day;

/// A measured position of a trip that the operator itself names. Nothing else may
/// be used: an estimated position is always on the planned line.
#[derive(Clone, Copy, Debug)]
pub struct Fix {
    pub trip: u32,
    pub day: Day,
    pub point: Point5,
    pub time: i64,
    pub bearing: Option<u16>,
    pub speed_kmh: Option<u8>,
}

/// Tells two trips apart. Only in memory, for some hours.
pub type TripKey = u64;

/// Different trips that must agree before anything is shown.
pub const TRIPS_TO_OPEN: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// Vehicles leave the planned line.
    Active,
    /// The last ones drove the planned line again: probably over.
    Ending,
    /// Nobody passed for a long time: at night, or on a rare line.
    Unknown,
    /// Several vehicles drove the planned line again.
    Over,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Ending => "ending",
            Self::Unknown => "unknown",
            Self::Over => "over",
        }
    }

    /// Does it still matter to someone who travels now?
    pub fn is_current(self) -> bool {
        matches!(self, Self::Active | Self::Ending)
    }
}

/// A line in one direction. By name: indexes change with the timetable.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineKey {
    pub route_id: String,
    pub direction: u32,
}

/// One way around, in one direction.
#[derive(Clone, Debug)]
pub struct Way {
    /// What vehicles drive instead.
    pub path: Vec<Point5>,
    /// The part of the planned line without them.
    pub skipped: Vec<Point5>,
    pub lines: Vec<(LineKey, String)>,
    pub trips: u32,
    pub state: State,
}

/// A stop between the two ends of a detour, away from the path.
#[derive(Clone, Debug)]
pub struct MissedStop {
    pub stop: u32,
    pub routes: Vec<String>,
}

/// The words of the operator on the same line.
#[derive(Clone, Debug)]
pub struct Notice {
    pub alert: Arc<Alert>,
    /// It names a stop there. Otherwise it may be about another place.
    pub is_same_place: bool,
}

/// Everything shown about one place: both directions of a closed road are one
/// detour.
#[derive(Clone, Debug)]
pub struct Detour {
    pub id: String,
    /// Made by the development tool.
    pub is_demo: bool,
    pub state: State,
    pub since: i64,
    pub last_seen: i64,
    /// First passage on the planned line, once it is over.
    pub ended: Option<i64>,
    pub trips: u32,
    pub ways: Vec<Way>,
    pub stops: Vec<MissedStop>,
    pub notices: Vec<Notice>,
    /// West, south, east, north.
    pub bounds: [f64; 4],
}

impl Detour {
    /// Many vehicles, or the operator says it too.
    pub fn is_confident(&self) -> bool {
        self.trips >= 5 || self.notices.iter().any(|n| n.is_same_place)
    }
}

/// The part of a pattern that a detour leaves out.
#[derive(Clone, Debug)]
pub struct Gap {
    /// Index in the list of detours.
    pub detour: usize,
    /// Distances along the shape of the pattern.
    pub from: f64,
    pub to: f64,
    /// Positions of the stops probably not served.
    pub missed: Vec<u32>,
}

/// A detour that only the operator speaks of.
#[derive(Clone, Debug)]
pub struct Announcement {
    pub alert: Arc<Alert>,
    /// Indexes in the timetable.
    pub stops: Vec<u32>,
}

/// All that is shown, computed once for each change.
#[derive(Default)]
pub struct Shown {
    /// Changes with the content.
    pub tag: u64,
    pub timetable: String,
    pub detours: Vec<Detour>,
    pub announcements: Vec<Announcement>,
    /// What each pattern leaves out.
    pub gaps: HashMap<u32, Vec<Gap>>,
}
