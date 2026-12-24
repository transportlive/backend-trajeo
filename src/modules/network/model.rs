//! Routes and stops are those of the timetable.

/// Indexes in the timetable, the best ones first.
#[derive(Debug, Default)]
pub struct Found {
    pub routes: Vec<u32>,
    pub stops: Vec<u32>,
}
