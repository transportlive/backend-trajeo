//! Statistics by route, stop and hour, computed while the service runs and kept
//! longer than the positions. They hold no trip, no vehicle and no rider.

pub mod area;
pub mod cell;
pub mod commute;
pub mod controller;
pub mod day;
pub mod dto;
mod file;
pub mod model;
mod month;
mod rebuild;
pub mod report;
pub mod response;
pub mod service;

pub use service::Stats;

#[cfg(test)]
mod tests;
