//! Who the operator is, and what it publishes.

use super::names::town;
use crate::carriers::model::{Capabilities, FeedKind, FeedSpec, Profile};
use crate::core::names::split_platform;
use crate::timetable::build::{Import, Limits};
use crate::timetable::naming::{Naming, TripIds};

pub static PROFILE: Profile = Profile {
    id: "tec",
    name: "TEC",
    short_name: "TEC",
    color: "FFCD00",
    text_color: "000000",
    region: "Wallonie",
    kinds: &["bus", "tram", "metro"],
    website: "https://www.letec.be/",
    languages: &["fr"],
    capabilities: Capabilities {
        measured_positions: true,
        delays: true,
        alerts: true,
        crowding: true,
        body: true,
    },
    credit: "Source: LETEC – Open Data",
    data_url: "https://data.belgianmobility.io/",
    license: "CC BY 4.0",
    archive_path: "gtfs/feed/tec/static",
};

pub static FEEDS: [FeedSpec; 3] = [
    FeedSpec {
        kind: FeedKind::TripUpdates,
        path: "gtfs/feed/tec/rt/trip-update",
        period: 60,
        max_bytes: 24 << 20,
        samples: "trip-updates",
        dated: true,
    },
    FeedSpec {
        kind: FeedKind::Alerts,
        path: "gtfs/feed/tec/rt/alert",
        period: 300,
        max_bytes: 8 << 20,
        samples: "alerts",
        dated: true,
    },
    FeedSpec {
        kind: FeedKind::Positions,
        path: "gtfs/feed/tec/rt/vehicle-position",
        period: 20,
        max_bytes: 4 << 20,
        samples: "vehicles",
        dated: true,
    },
];

pub const NAMING: Naming = Naming { carrier: "tec", feed: "tec", trip_ids: TripIds::Text };

pub const IMPORT: Import = Import {
    naming: NAMING,
    // The largest file has 500 MB and 5.6 million rows.
    limits: Limits { file_bytes: 1_000_000_000, rows: 12_000_000 },
    clean_name: town,
    platform: |name| split_platform(name, &["quai", "perron", "perron/quai"]),
    tracks: None,
};

/// Former regional companies, by the first letter of the route ids. Each
/// numbers its lines on its own.
pub const AREAS: [(char, &str); 6] = [
    ('B', "Brabant wallon"),
    ('C', "Charleroi"),
    ('H', "Hainaut"),
    ('L', "Liège-Verviers"),
    ('N', "Namur"),
    ('X', "Luxembourg"),
];
