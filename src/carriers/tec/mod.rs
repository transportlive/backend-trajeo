//! TEC, the public transport of Wallonia. Its feeds are plain GTFS and
//! GTFS-realtime.

pub mod controller;
pub mod dto;
pub mod model;
mod names;
pub mod response;
pub mod service;

use anyhow::Result;

use super::model::{Context, FeedKind, FeedSpec, Profile, Realtime, TicketInfo};
use super::{Carrier, Decoder};
use crate::timetable::build::Import;

pub struct Tec;

impl Carrier for Tec {
    fn profile(&self) -> &'static Profile {
        &model::PROFILE
    }

    fn import(&self) -> Import {
        model::IMPORT
    }

    fn feeds(&self) -> &'static [FeedSpec] {
        &model::FEEDS
    }

    fn decoder(&self) -> Box<dyn Decoder> {
        Box::new(service::TecFeeds)
    }

    fn tickets(&self) -> TicketInfo {
        TicketInfo::Checked(include_str!("../../../config/tickets.json"))
    }

    fn area(&self, route: &str) -> Option<&'static str> {
        service::area(route)
    }
}

impl Decoder for service::TecFeeds {
    fn decode(&mut self, kind: FeedKind, bytes: &[u8], _: &Context) -> Result<Realtime> {
        service::decode(kind, bytes)
    }
}
