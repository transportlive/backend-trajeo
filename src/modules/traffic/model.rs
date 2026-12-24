//! What the module knows and says of the road.

use crate::core::time::{iso_weekday, local_day, local_hour};

/// How the buses get on along a section, compared with what is normal there.
/// Nothing is said of the sections without enough buses: they are unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Free,
    Slow,
    Jammed,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Slow => "slow",
            Self::Jammed => "jammed",
        }
    }
}

/// What the buses are compared with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference {
    /// What was measured on this section on other days, at this kind of hour.
    Usual,
    /// The running time planned by the operator.
    Timetable,
}

impl Reference {
    pub fn name(self) -> &'static str {
        match self {
            Self::Usual => "usual",
            Self::Timetable => "timetable",
        }
    }
}

/// The way of one trip along one section.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pass {
    pub section: u32,
    /// Tells two trips apart, for as long as the pass is kept.
    pub trip: u32,
    /// When it left the section.
    pub time: i64,
    /// Seconds for one metre, without the time spent at the stops.
    pub pace: f32,
    /// The same, as planned.
    pub planned: f32,
}

/// What is published of a section.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Verdict {
    pub section: u32,
    pub state: State,
    /// Different trips behind the state: never fewer than three.
    pub trips: u8,
    /// Times slower than normal, in halves: 4 = twice as long.
    pub halves: u8,
    /// Age of the oldest of these passages.
    pub minutes: u8,
    pub reference: Reference,
}

/// Kinds of hours with their own usual speed.
pub const HOURS: usize = 6;

/// Working days: morning, middle of the day, end of the afternoon, the rest. The
/// week-end: the day, the rest.
pub fn kind_of_hour(time: i64) -> usize {
    let (hour, weekday) = (local_hour(time), iso_weekday(local_day(time)));
    match (weekday, hour) {
        (6 | 7, 9..19) => 4,
        (6 | 7, _) => 5,
        (_, 7..9) => 0,
        (_, 9..15) => 1,
        (_, 15..19) => 2,
        _ => 3,
    }
}
