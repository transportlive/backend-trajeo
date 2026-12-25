//! "Your 07:42 bus is not running": looks at the usual departure of a commute shortly
//! before it leaves, and tells its owner once, with the next departure.
//!
//! `watch` finds the departure and what the operator says of it, `news` decides what is
//! worth telling, `words` writes it, `round` runs all of it every 30 seconds.

pub mod controller;
pub mod dto;
pub mod model;
pub mod news;
pub mod repository;
pub mod response;
pub mod round;
pub mod service;
pub mod watch;
pub mod words;
