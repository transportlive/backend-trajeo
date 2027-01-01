//! E-mails: what waits, the texts, and the way to the server of the provider.
//!
//! The other modules say what happened (`service::put`), in the transaction that writes
//! it. A task sends it later: no request ever waits for a mail server.

pub mod controller;
pub mod dto;
pub mod model;
mod render;
pub mod repository;
pub mod response;
pub mod service;
mod texts;
mod transport;
