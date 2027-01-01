//! Who the operator is, and what it publishes.

use super::names::readable;
use crate::carriers::model::{Capabilities, FeedKind, FeedSpec, Profile};
use crate::timetable::build::{Import, Limits, whole};
use crate::timetable::naming::{Naming, TripIds};

pub static PROFILE: Profile = Profile {
    id: "stib",
    name: "STIB-MIVB",
    short_name: "STIB",
    color: "0F4C81",
    text_color: "FFFFFF",
    region: "Bruxelles",
    kinds: &["metro", "tram", "bus"],
    website: "https://www.stib-mivb.be/index.htm?l=fr",
    languages: &["fr", "nl", "en"],
    // No delay: the positions come without the trip.
    capabilities: Capabilities {
        measured_positions: true,
        delays: false,
        alerts: true,
        crowding: true,
        body: true,
    },
    credit: "Source: STIB-MIVB – Open Data",
    data_url: "https://data.belgianmobility.io/",
    license: "CC BY 4.0",
    archive_path: "gtfs/feed/stibmivb/static",
};

pub static FEEDS: [FeedSpec; 3] = [
    FeedSpec {
        kind: FeedKind::WaitingTimes,
        path: "datasets/stibmivb/rt/WaitingTimes",
        period: 120,
        max_bytes: 4 << 20,
        samples: "waiting",
        dated: false,
    },
    FeedSpec {
        kind: FeedKind::Alerts,
        path: "datasets/stibmivb/rt/TravellersInformation",
        period: 300,
        max_bytes: 2 << 20,
        samples: "alerts",
        dated: false,
    },
    FeedSpec {
        kind: FeedKind::Positions,
        path: "datasets/stibmivb/rt/VehiclePositions",
        period: 30,
        max_bytes: 1 << 20,
        samples: "vehicles",
        dated: false,
    },
];

pub const NAMING: Naming = Naming { carrier: "stib", feed: "", trip_ids: TripIds::Decimal };

pub const IMPORT: Import = Import {
    naming: NAMING,
    // The largest file has 2 million rows.
    limits: Limits { file_bytes: 600_000_000, rows: 6_000_000 },
    clean_name: readable,
    platform: whole,
    tracks: None,
};
