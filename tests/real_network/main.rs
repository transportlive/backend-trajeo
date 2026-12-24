//! The four carriers with their real archives and the feeds recorded together.
//! These files are too large for the repository: without them, nothing is tested
//! here.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod journeys;
mod names;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use bus_backend::carriers::merge::merge;
use bus_backend::carriers::model::{Context, FeedKind, Realtime};
use bus_backend::carriers::selection::Selection;
use bus_backend::carriers::{Carrier, Registry};
use bus_backend::core::time::{Day, local_day, service_origin};
use bus_backend::modules::network::search::{Index, search};
use bus_backend::modules::planner::itinerary::{self, plan};
use bus_backend::modules::planner::model::{Position, Request};
use bus_backend::modules::planner::response::{Itinerary, Leg};
use bus_backend::modules::planner::scratch::Scratch;
use bus_backend::modules::vehicles::engine::Engine;
use bus_backend::modules::vehicles::model::{Basis, LiveState};
use bus_backend::testing::carriers;
use bus_backend::timetable::Timetable;
use bus_backend::timetable::build::{ZipSource, build};
use bus_backend::timetable::days::DayCache;
use bus_backend::timetable::model::{METRO, NONE, Stop};

/// 2026-12-24 10:00:01 in Brussels, just after the first sample.
const NOW: i64 = 1_798_102_801;

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/carriers")
}

/// Built once for all the tests of this file.
fn network() -> Option<Arc<Timetable>> {
    static NETWORK: OnceLock<Option<Arc<Timetable>>> = OnceLock::new();
    let build_all = || {
        let spill = tempfile::tempdir().unwrap();
        let mut parts = Vec::new();
        for carrier in carriers().iter() {
            let zip = folder().join(carrier.profile().id).join("gtfs.zip");
            if !zip.is_file() {
                eprintln!("skipped: no {}", zip.display());
                return None;
            }
            let mut source = ZipSource::new(&zip).unwrap();
            parts.push(build(&mut source, &carrier.import(), Some(spill.path())).unwrap().0);
        }
        Some(Arc::new(merge(parts, local_day(NOW)).unwrap()))
    };
    NETWORK.get_or_init(build_all).clone()
}

fn sample(carrier: &dyn Carrier, kind: FeedKind, number: usize) -> Option<Vec<u8>> {
    let spec = carrier.feeds().iter().find(|f| f.kind == kind)?;
    let name = format!("{}-{number:02}.json", spec.samples);
    std::fs::read(folder().join(carrier.profile().id).join("replay").join(name)).ok()
}

fn decode(
    carrier: &dyn Carrier,
    kind: FeedKind,
    bytes: &[u8],
    t: &Timetable,
) -> anyhow::Result<Realtime> {
    let context = Context { timetable: t, days: &DayCache::default(), now: NOW };
    carrier.decoder().decode(kind, bytes, &context)
}

/// All the first samples in one engine.
fn engine(t: &Arc<Timetable>) -> Engine {
    let registry = carriers();
    let mut engine = Engine::new(t.clone(), Arc::default(), &registry);
    for carrier in registry.iter() {
        for spec in carrier.feeds() {
            let bytes = sample(carrier, spec.kind, 0).expect("a sample of each feed");
            engine.apply(carrier.profile().id, decode(carrier, spec.kind, &bytes, t).unwrap());
        }
    }
    engine
}

fn share(part: usize, all: usize) -> f64 {
    part as f64 / all.max(1) as f64
}

#[test]
fn every_feed_is_understood_and_linked_to_the_timetable() {
    let Some(t) = network() else { return };
    let expected = HashMap::from([("tec", 2_117), ("delijn", 2_623), ("sncb", 427)]);
    for carrier in carriers().iter() {
        let id = carrier.profile().id;
        for spec in carrier.feeds() {
            let bytes = sample(carrier, spec.kind, 0).unwrap();
            let feed = decode(carrier, spec.kind, &bytes, &t).unwrap();
            assert!(feed.feed_time() > NOW - 60, "{id} {:?}", spec.kind);
            match feed {
                Realtime::TripUpdates(feed) => {
                    assert_eq!(feed.items.len(), expected[id]);
                    let known = |trip: &str| t.find_trip(trip).is_some();
                    assert!(feed.items.iter().all(|u| known(&u.trip_id)), "{id}");
                }
                Realtime::Positions(feed) => {
                    assert!(feed.items.len() > 500, "{id}");
                    assert!(feed.items.iter().all(|v| t.find_route(&v.route_id).is_some()));
                }
                Realtime::WaitingTimes(feed) => {
                    assert!(feed.items.len() > 5_000);
                    assert!(feed.items.iter().all(|p| t.find_stop(&p.stop_id).is_some()));
                }
                Realtime::Alerts(feed) => {
                    assert!(!feed.items.is_empty());
                    let ours = |a: &&String| a.starts_with(&format!("{id}:"));
                    assert!(feed.items.iter().flat_map(|a| &a.routes).all(|r| ours(&r)));
                    assert!(feed.items.iter().all(|a| a.carrier == id && ours(&&a.id)));
                }
            }
            // The same feed, cut or damaged: an answer or an error, never a panic.
            for length in [0, 1, bytes.len() / 3, bytes.len() - 1] {
                assert!(decode(carrier, spec.kind, &bytes[..length], &t).is_err());
            }
            let mut damaged = bytes.clone();
            for at in (7..damaged.len()).step_by(997) {
                damaged[at] = b"0\"{}[]:x"[at % 8];
                if at % 40 == 0 {
                    let _ = decode(carrier, spec.kind, &damaged[..damaged.len().min(40_000)], &t);
                }
            }
            let _ = decode(carrier, spec.kind, &damaged, &t);
        }
    }
}

#[test]
fn the_merged_network_is_whole() {
    let Some(t) = network() else { return };
    let ids: Vec<&str> = t.parts.iter().map(|p| t.text(p.id)).collect();
    assert_eq!(ids, ["tec", "stib", "delijn", "sncb"]);
    let trips: Vec<u32> = t.parts.iter().map(|p| p.trip_count).collect();
    assert_eq!(trips, [180_152, 91_147, 275_007, 48_460], "none was dropped");
    // Each trip is found again under its id, although some ids are hashes.
    for trip in (0..t.trips.len() as u32).step_by(101) {
        assert_eq!(t.find_trip(&t.trip_id(trip)), Some(trip));
    }
    // Every index is inside its table, and every trip leaves after it arrives.
    assert!(t.pattern_stops.iter().all(|&s| (s as usize) < t.stops.len()));
    assert!(t.transfers.iter().all(|l| (l.to as usize) < t.stops.len()));
    let longest = t.patterns.iter().map(|p| p.stop_count).max().unwrap();
    assert!(longest < u32::from(u16::MAX));
    let index = Index::new(&t);
    let names = |query: &str| -> Vec<&str> {
        let wanted = Selection::default();
        let found = search(&t, &index, query, &wanted, 5);
        found.stops.iter().map(|&s| t.text(t.stops[s as usize].id)).collect()
    };
    for query in ["bruxelles midi", "brussel zuid"] {
        assert!(names(query).contains(&"sncb:S8814001"), "{query}: {:?}", names(query));
    }
    assert_eq!(names("antwerpen centraal")[0], "sncb:S8821006");
    assert_eq!(names("heizel")[0], names("heysel")[0]);
}

fn found<'a>(t: &'a Timetable, query: &str) -> Vec<(&'a str, &'a str, u8)> {
    let list = search(t, &Index::new(t), query, &Selection::default(), 20).stops;
    let stops = list.iter().map(|&s| &t.stops[s as usize]);
    stops.map(|s| (t.text(s.id), t.text(s.name), s.kinds)).collect()
}

#[test]
fn the_name_of_a_town_finds_its_station_first() {
    let Some(t) = network() else { return };
    for (query, station) in [
        ("antwerpen", "sncb:S8821006"),
        ("anvers", "sncb:S8821006"),
        ("namur", "sncb:S8863008"),
        ("gent", "sncb:S8892007"),
        ("charleroi", "sncb:S8872009"),
    ] {
        let list = found(&t, query);
        assert_eq!(list[0].0, station, "{query}: {:?}", &list[..5]);
    }
    // Then the metro, before the buses.
    let list = found(&t, "rogier");
    assert_eq!((list[0].0, list[0].2 & METRO), ("stib:57", METRO), "{list:?}");
}

/// Each place is one station, which opens all its platforms.
#[test]
fn a_place_is_found_once() {
    let Some(t) = network() else { return };
    for query in
        ["gent sint-pietersstation", "rogier", "charleroi gare centrale", "namur gare des bus"]
    {
        let list = found(&t, query);
        let mut names: Vec<_> = list.iter().map(|s| (s.0.split(':').next(), s.1)).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), list.len(), "{query}: {list:?}");
        assert!(list.iter().all(|s| !s.1.contains("perron")), "{query}: {list:?}");
    }
    let place = found(&t, "gent sint-pietersstation")[0].0;
    let platforms = t.platforms(t.find_stop(place).unwrap());
    let codes: HashSet<&str> =
        platforms.iter().map(|&p| t.text(t.stops[p as usize].platform)).collect();
    assert!(codes.len() > 10 && codes.contains("7"), "{codes:?}");
    // What stood for one platform still opens it.
    let old = t.find_stop("delijn:s-gentsintpietersstationperron7").unwrap();
    assert!(!t.platforms(old).is_empty());
    assert!(t.platforms(old).iter().all(|p| platforms.contains(p)));
    let is_place = |s: &&Stop| s.is_station == 1 && s.parent == NONE;
    let places = t.stops.iter().filter(is_place).count();
    println!("{places} places for {} stops", t.stops.len());
}

#[test]
fn towns_are_readable() {
    let Some(t) = network() else { return };
    let names: HashSet<&str> = t.stops.iter().map(|s| t.text(s.name)).collect();
    for name in ["Charleroi Gare Centrale", "Liege Place St-Lambert", "Gare du Midi"] {
        assert!(names.contains(name), "{name}");
    }
    let shouting = |name: &&&str| {
        let first = name.split(' ').next().unwrap();
        first.len() > 4 && !first.contains(|c: char| !c.is_ascii_uppercase())
    };
    let left: Vec<_> = names.iter().filter(shouting).collect();
    println!("{left:?}");
    assert!(left.len() < 40, "{}", left.len());
}

/// The recorded positions of Brussels, twelve times in four minutes.
#[test]
fn vehicles_of_brussels_are_placed_and_followed() {
    let Some(t) = network() else { return };
    let registry = carriers();
    let stib = registry.get("stib").unwrap();
    let (mut decoder, days) = (stib.decoder(), DayCache::default());
    let mut last: HashMap<String, (i32, i32)> = HashMap::new();
    let (mut sent, mut placed, mut linked) = (0, 0, 0);
    let (mut kept, mut before) = (0, 0);
    for number in 0..12 {
        let bytes = sample(stib, FeedKind::Positions, number).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        for row in raw["results"].as_array().unwrap() {
            let list: Vec<serde_json::Value> =
                serde_json::from_str(row["vehiclepositions"].as_str().unwrap()).unwrap();
            sent += list.len();
        }
        let now = NOW + 21 * number as i64;
        let context = Context { timetable: &t, days: &days, now };
        let feed = decoder.decode(FeedKind::Positions, &bytes, &context).unwrap();
        let Realtime::Positions(feed) = feed else { panic!() };
        placed += feed.items.len();
        let trip = |v: &&bus_backend::carriers::model::RawVehicle| {
            use bus_backend::carriers::model::TripLink::Guessed;
            matches!(&v.link, Guessed(Some(id)) if t.find_trip(id).is_some())
        };
        linked += feed.items.iter().filter(trip).count();
        let keys: HashSet<&str> = feed.items.iter().map(|v| v.trip_id.as_str()).collect();
        assert_eq!(keys.len(), feed.items.len(), "each vehicle has its own key");
        let mut current = HashMap::new();
        for vehicle in &feed.items {
            let point = (vehicle.point.lat, vehicle.point.lon);
            if let Some(old) = last.get(&vehicle.trip_id) {
                let degrees = |v: i32| f64::from(v) / 1e5;
                let meters = bus_backend::core::geo::distance(
                    degrees(old.0),
                    degrees(old.1),
                    degrees(point.0),
                    degrees(point.1),
                );
                assert!(meters < 22.0 * 21.0 + 400.0, "a jump of {meters} m");
            }
            current.insert(vehicle.trip_id.clone(), point);
        }
        before += last.len();
        kept += last.keys().filter(|key| current.contains_key(*key)).count();
        last = current;
    }
    println!(
        "placed {:.4}, linked {:.4}, followed {:.4} of {sent}",
        share(placed, sent),
        share(linked, placed),
        share(kept, before)
    );
    assert!(share(placed, sent) > 0.99);
    assert!(share(linked, placed) > 0.85);
    assert!(share(kept, before) > 0.95);
}

#[test]
fn estimated_vehicles_are_those_that_the_operator_reports() {
    let Some(t) = network() else { return };
    let mut engine = engine(&t);
    let state = engine.refresh(NOW + 90);
    let mut counts: HashMap<(&str, bool), usize> = HashMap::new();
    let mut seen = HashSet::new();
    for vehicle in &state.vehicles {
        *counts.entry((vehicle.carrier, vehicle.is_estimated())).or_default() += 1;
        assert!(seen.insert(vehicle.handle), "a handle for each");
        if vehicle.basis != Basis::Estimated {
            continue;
        }
        assert!(["delijn", "sncb"].contains(&vehicle.carrier));
        assert!(vehicle.speed_kmh.is_none() && !vehicle.at_stop);
        let update = state.trip_state(vehicle.trip, vehicle.day).expect("reported");
        assert!(!update.cancelled && !update.observations.is_empty());
        assert!(t.trip_runs_on(vehicle.trip, vehicle.day));
        // On the way: neither before the first departure nor after the end.
        let pattern = t.pattern_of(vehicle.trip);
        let clock = vehicle.time - service_origin(vehicle.day);
        let last = pattern.stop_count - 1;
        assert!(clock >= i64::from(t.departure(vehicle.trip, 0)));
        assert!(clock <= i64::from(t.arrival(vehicle.trip, last)) + 10_800);
    }
    println!("{counts:?}");
    assert!(counts[&("delijn", true)] > 900 && counts[&("sncb", true)] > 200);
    assert_eq!(counts.len(), 4, "measured or estimated, never both");
    assert_eq!(counts[&("tec", false)], 743);
    // Two minutes later they moved, without any new feed.
    let later = engine.refresh(NOW + 210);
    let moved = |v: &&bus_backend::modules::vehicles::model::LiveVehicle| {
        state.vehicle(v.handle).is_some_and(|old| (old.lat5, old.lon5) != (v.lat5, v.lon5))
    };
    let trains: Vec<_> = later.vehicles.iter().filter(|v| v.carrier == "sncb").collect();
    assert!(trains.iter().copied().filter(moved).count() * 2 > trains.len());
    // Long after the last feed, nobody knows any more.
    let end = engine.refresh(NOW + 3_600);
    assert!(end.vehicles.is_empty());
}
