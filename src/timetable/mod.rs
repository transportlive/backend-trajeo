//! Compact timetable: built from GTFS, kept in a snapshot file, read by every
//! module. It knows neither the modules nor the carriers.

pub mod array;
pub mod build;
mod check;
pub mod days;
pub mod model;
pub mod naming;
pub mod rails;
pub mod snapshot;
pub mod station_words;

pub use model::Timetable;

#[cfg(test)]
mod tests;
