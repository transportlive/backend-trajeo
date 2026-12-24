//! Punctuality of the whole network and of each line, by day, week, month and
//! year, kept for good. See `docs/network-statistics.md`.

mod answers;
mod block;
mod calendar;
mod cell;
mod container;
pub mod controller;
mod cube;
pub mod day;
pub mod directory;
pub mod dto;
mod journal;
pub mod model;
pub mod period;
mod recorder;
pub mod report;
pub mod repository;
pub mod response;
pub mod service;

pub use recorder::{NetworkStatistics, lines_of};

#[cfg(test)]
mod tests;
