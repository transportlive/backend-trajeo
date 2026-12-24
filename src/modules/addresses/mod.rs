//! Self-hosted address search on a compact read-only index file.
//!
//! The street directory (about 5 MB) is held in memory. House numbers stay on
//! disk and are read per street with positioned reads, so no memory mapping and
//! no `unsafe` are needed. Queries are personal data: nothing here logs them,
//! and no error carries them.

mod book;
pub mod build;
pub mod controller;
pub mod dto;
mod format;
pub mod model;
mod query;
pub mod response;
pub mod service;
pub mod stops;
mod text;

pub use book::AddressBook;
pub use format::AddressIndex;
pub use model::{Hit, Kind};
pub use stops::{StopHit, search_stops};

#[cfg(test)]
mod tests;
