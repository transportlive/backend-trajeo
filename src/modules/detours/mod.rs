//! Detours: vehicles that leave their planned line at the same place, go the same
//! way around and come back at the same place.

mod announce;
pub mod controller;
pub mod detector;
pub mod dto;
pub mod model;
mod picture;
pub mod repository;
pub mod response;
pub mod service;
mod tracker;

pub use tracker::Detours;
