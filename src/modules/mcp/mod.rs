//! Model Context Protocol: the public data as tools for AI agents, at `/v1/mcp`.
//!
//! A small implementation of what a read-only server needs: one JSON answer for
//! each request, no session, no stream. `docs/developers.md` names the clients.

mod catalog;
pub mod controller;
pub mod dto;
pub mod model;
pub mod protocol;
mod resources;
pub mod response;
pub mod service;
mod text;
mod tools;
