//! Who the operator is, and what it publishes.

use crate::carriers::model::{Capabilities, FeedKind, FeedSpec, Profile};
use crate::core::names::split_platform;
use crate::timetable::build::{Import, Limits};
use crate::timetable::naming::{Naming, TripIds};

pub static PROFILE: Profile = Profile {
    id: "delijn",
    name: "De Lijn",
    short_name: "De Lijn",
    color: "FFDD00",
    text_color: "000000",
    region: "Vlaanderen",
    kinds: &["bus", "tram"],
    website: "https://www.delijn.be/",
    languages: &["nl"],
    capabilities: Capabilities {
        measured_positions: false,
        delays: true,
        alerts: true,
        crowding: true,
        body: false,
    },
    credit: "Source: De Lijn – Open Data",
    data_url: "https://data.belgianmobility.io/",
    license: "CC BY 4.0",
    archive_path: "gtfs/feed/delijn/static",
};

pub static FEEDS: [FeedSpec; 2] = [
    FeedSpec {
        kind: FeedKind::TripUpdates,
        path: "gtfs/feed/delijn/rt/trip-update",
        period: 90,
        max_bytes: 24 << 20,
        samples: "trip-updates",
        dated: true,
    },
    FeedSpec {
        kind: FeedKind::Alerts,
        path: "gtfs/feed/delijn/rt/alert",
        period: 600,
        max_bytes: 12 << 20,
        samples: "alerts",
        dated: true,
    },
];

pub const NAMING: Naming = Naming { carrier: "delijn", feed: "delijn", trip_ids: TripIds::Hashed };

pub const IMPORT: Import = Import {
    naming: NAMING,
    // The largest file has 1.32 GB and 8 million rows.
    limits: Limits { file_bytes: 2_500_000_000, rows: 16_000_000 },
    clean_name: str::to_owned,
    platform: |name| split_platform(name, &["perron"]),
    tracks: None,
};
