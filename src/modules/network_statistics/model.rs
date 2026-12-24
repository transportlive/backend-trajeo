//! What is asked, and the vocabulary shared by the files of the module.

use crate::core::time::Day;

pub use super::cell::Cell;
pub use super::period::{Period, Unit};

/// A line as the timetable of today describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineInfo {
    pub id: String,
    pub carrier: String,
    pub kind: String,
    pub short_name: String,
    pub long_name: String,
}

/// A carrier and a kind of vehicle: what the network figures are split by.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Series {
    pub carrier: String,
    pub kind: String,
}

/// Which days of a period count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DayFilter {
    #[default]
    All,
    /// Monday to Friday, without the public holidays.
    Working,
    /// Saturdays, Sundays and public holidays.
    Resting,
}

/// What the figures are about.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Scope {
    pub carrier: Option<String>,
    pub kind: Option<String>,
    pub days: DayFilter,
}

impl Scope {
    pub fn holds(&self, series: &Series) -> bool {
        self.carrier.as_ref().is_none_or(|c| *c == series.carrier)
            && self.kind.as_ref().is_none_or(|k| *k == series.kind)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Order {
    /// Least punctual first.
    #[default]
    Late,
    Punctual,
    /// Largest share of cancelled trips first.
    Cancelled,
}

/// First and last day, both included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub from: Day,
    pub to: Day,
}

/// Why two periods should not be compared without care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caveat {
    /// Not the same part of the time was observed, or too little of it.
    Coverage,
    /// Not the same carriers.
    Carriers,
    /// Not the same share of weekends and public holidays.
    Days,
    /// Too few trips on one side.
    Sample,
}

impl Caveat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Coverage => "coverage",
            Self::Carriers => "carriers",
            Self::Days => "days",
            Self::Sample => "sample",
        }
    }
}
