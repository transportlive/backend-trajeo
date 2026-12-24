//! STIB-MIVB, the public transport of Brussels. The timetable is GTFS; the
//! realtime datasets have a format of their own, see `dto`.

pub mod controller;
pub mod dto;
pub mod model;
mod names;
mod placing;
pub mod response;
pub mod service;
#[cfg(test)]
mod tests;
mod tracking;

use anyhow::Result;

use super::model::{Context, FeedKind, FeedSpec, Profile, Realtime, TicketInfo};
use super::{Carrier, Decoder};
use crate::timetable::build::Import;

pub struct Stib;

impl Carrier for Stib {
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
        Box::<service::StibFeeds>::default()
    }

    fn tickets(&self) -> TicketInfo {
        TicketInfo::Website(model::PROFILE.website)
    }
}

impl Decoder for service::StibFeeds {
    fn decode(&mut self, kind: FeedKind, bytes: &[u8], context: &Context) -> Result<Realtime> {
        self.read(kind, bytes, context)
    }
}
