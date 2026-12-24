//! What a question about the past asks for, and what a circle answers.

use crate::carriers::selection::Selection;
use crate::core::circle::Circle;
use crate::core::geo::BBox;

/// Interval between recorded frames.
pub const STEP_SECONDS: i64 = 30;
/// Length of a file of positions.
pub const BLOCK_SECONDS: i64 = 900;
/// Longest film of the map.
pub const MAX_RANGE: i64 = 1_800;

pub struct RangeQuery {
    pub from: i64,
    pub to: i64,
    /// Minimum seconds between two frames.
    pub step: i64,
    pub bbox: Option<BBox>,
    pub circle: Option<Circle>,
    pub routes: Vec<String>,
    pub selection: Selection,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passage {
    /// First instant inside the circle, estimated between two frames.
    pub time: i64,
    /// Position in `Passages::routes`.
    pub route: u32,
    /// Whole minutes.
    pub delay: Option<i16>,
}

#[derive(Debug, Default)]
pub struct Passages {
    pub list: Vec<Passage>,
    pub routes: Vec<String>,
    /// Recorded steps of each block of the period: start and one bit for each.
    pub recorded: Vec<(i64, u32)>,
}

#[derive(Debug)]
pub enum ZoneError {
    /// The client left.
    Stopped,
    /// The index of the recent history is still being written.
    NotReady,
    Failed(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for ZoneError {
    fn from(error: E) -> Self {
        Self::Failed(error.into())
    }
}
