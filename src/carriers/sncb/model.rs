//! Who the operator is, and what it publishes.

use crate::carriers::model::{Capabilities, FeedKind, FeedSpec, Profile};
use crate::timetable::build::{Import, Limits, whole};
use crate::timetable::naming::{Naming, TripIds};
use crate::timetable::rails::BELGIUM;

pub static PROFILE: Profile = Profile {
    id: "sncb",
    name: "SNCB-NMBS",
    short_name: "SNCB",
    color: "016AB3",
    text_color: "FFFFFF",
    region: "Belgique",
    kinds: &["train", "bus"],
    website: "https://www.belgiantrain.be/",
    languages: &["fr", "nl", "de", "en"],
    capabilities: Capabilities {
        measured_positions: false,
        delays: true,
        alerts: true,
        crowding: true,
        body: false,
    },
    credit: "Source: SNCB-NMBS – Open Data",
    data_url: "https://data.belgianmobility.io/",
    license: "CC BY 4.0",
    archive_path: "gtfs/feed/nmbssncb/static",
};

pub static FEEDS: [FeedSpec; 2] = [
    FeedSpec {
        kind: FeedKind::TripUpdates,
        path: "gtfs/feed/nmbssncb/rt/trip-update",
        period: 90,
        max_bytes: 6 << 20,
        samples: "trip-updates",
        dated: true,
    },
    FeedSpec {
        kind: FeedKind::Alerts,
        path: "gtfs/feed/nmbssncb/rt/alert",
        period: 300,
        max_bytes: 4 << 20,
        samples: "alerts",
        dated: true,
    },
];

pub const NAMING: Naming = Naming { carrier: "sncb", feed: "nmbssncb", trip_ids: TripIds::Text };

pub const IMPORT: Import = Import {
    naming: NAMING,
    // The largest file has 36 MB and 1.2 million rows.
    limits: Limits { file_bytes: 400_000_000, rows: 6_000_000 },
    clean_name: str::to_owned,
    platform: whole,
    tracks: Some(BELGIUM),
};
