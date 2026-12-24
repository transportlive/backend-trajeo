//! Static timetable: build from GTFS, snapshot file, compact model.

pub mod build;
pub mod days;
pub mod model;
pub mod search;
pub mod snapshot;

pub use model::Timetable;

#[cfg(test)]
mod tests;
