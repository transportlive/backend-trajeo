//! The state of the road, seen from the buses. A beta; see `docs/traffic.md`.

pub mod controller;
pub mod dto;
pub mod follow;
pub mod frequency;
mod judge;
pub mod model;
mod references;
mod repository;
mod response;
pub mod sections;
pub mod service;
mod watch;

pub use watch::{REFRESH_SECONDS, Traffic};

#[cfg(test)]
mod tests;
