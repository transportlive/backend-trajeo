//! SNCB-NMBS, the trains of Belgium. GTFS and GTFS-realtime, without positions:
//! they are estimated. The stop ids of the realtime feed announce the platforms.

pub mod controller;
pub mod dto;
pub mod model;
pub mod response;
pub mod service;

use anyhow::Result;

use super::model::{Context, FeedKind, FeedSpec, Profile, Realtime, TicketInfo};
use super::{Carrier, Decoder};
use crate::timetable::build::Import;

pub struct Sncb;

impl Carrier for Sncb {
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
        Box::new(service::SncbFeeds)
    }

    fn tickets(&self) -> TicketInfo {
        TicketInfo::Website(model::PROFILE.website)
    }
}

impl Decoder for service::SncbFeeds {
    fn decode(&mut self, kind: FeedKind, bytes: &[u8], _: &Context) -> Result<Realtime> {
        service::decode(kind, bytes)
    }
}
