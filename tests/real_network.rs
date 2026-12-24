//! The four carriers with their real archives and the feeds recorded together.
//! These files are too large for the repository: without them, nothing is tested
//! here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use bus_backend::carriers::merge::merge;
use bus_backend::carriers::model::{Context, FeedKind, Realtime};
use bus_backend::carriers::{Carrier, Registry};
use bus_backend::core::time::{Day, local_day, service_origin};
use bus_backend::modules::network::model::Selection;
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
        Some(Arc::new(merge(parts).unwrap()))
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
    let names = |query: &str| -> Vec<&str> {
        let wanted = Selection::default();
        let found = bus_backend::modules::network::search::search(&t, query, &wanted, 5);
        found.stops.iter().map(|&s| t.text(t.stops[s as usize].id)).collect()
    };
    for query in ["bruxelles midi", "brussel zuid"] {
        assert!(names(query).contains(&"sncb:S8814001"), "{query}: {:?}", names(query));
    }
    assert_eq!(names("antwerpen centraal")[0], "sncb:S8821006");
    assert_eq!(names("heizel")[..], names("heysel")[..]);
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

const NAMUR: (f64, f64) = (50.4646, 4.8661);
const ATOMIUM: (f64, f64) = (50.8949, 4.3415);
const GHENT: (f64, f64) = (51.0536, 3.7253);
const ANTWERP: (f64, f64) = (51.2203, 4.4015);
const CHARLEROI: (f64, f64) = (50.4114, 4.4446);
/// Next to the stop Delporte of the STIB.
const ETTERBEEK: (f64, f64) = (50.8245, 4.3860);

fn request(from: (f64, f64), to: (f64, f64), time: i64, arrive_by: bool) -> Request {
    let position = |(lat, lon)| Position { lat, lon };
    Request {
        from: position(from),
        to: position(to),
        time,
        arrive_by,
        max_walk_meters: itinerary::DEFAULT_WALK_METERS,
        selection: Selection::default(),
    }
}

fn scratch(t: &Timetable) -> Scratch {
    Scratch::new(t.stops.len(), t.patterns.len())
}

/// Finds a ride again in the timetable, without the help of the planner.
fn check_ride(state: &LiveState, leg: &Leg) {
    let t = &state.timetable;
    let trip = t.find_trip(leg.trip_id.as_ref().unwrap()).expect("a trip of the timetable");
    let pattern = t.pattern_of(trip);
    let route = t.route_of(trip);
    assert_eq!(leg.route_id.as_deref(), Some(t.text(route.id)));
    let carrier = leg.carrier_id.as_deref().unwrap();
    assert!(t.text(route.id).starts_with(&format!("{carrier}:")));
    let scheduled = (leg.scheduled_departure.unwrap(), leg.scheduled_arrival.unwrap());
    let station = |stop: u32| {
        let stop = &t.stops[stop as usize];
        if stop.parent == u32::MAX {
            t.text(stop.id)
        } else {
            t.text(t.stops[stop.parent as usize].id)
        }
    };
    let same_place = |position: u32, id: &str| {
        let stop = t.find_stop(id).unwrap();
        station(t.stop_at(pattern, position)) == station(stop)
    };
    // Some lines pass twice at a stop.
    let runs = |day: Day| {
        let origin = service_origin(day);
        let at = |p: u32| {
            origin + i64::from(t.departure(trip, p)) == scheduled.0
                && same_place(p, leg.from.stop_id.as_ref().unwrap())
        };
        let end = |p: u32| {
            origin + i64::from(t.arrival(trip, p)) == scheduled.1
                && same_place(p, leg.to.stop_id.as_ref().unwrap())
        };
        t.trip_runs_on(trip, day)
            && (0..pattern.stop_count).any(|a| at(a) && (a + 1..pattern.stop_count).any(end))
    };
    let today = local_day(scheduled.0);
    assert!(runs(today) || runs(today - 1), "{:?} is not in the timetable", leg.trip_id);
    assert!(leg.departure <= leg.arrival);
}

fn check(state: &LiveState, journey: &Itinerary, request: &Request) {
    let t = &state.timetable;
    let legs = &journey.legs;
    assert!(legs.windows(2).all(|w| w[0].arrival <= w[1].departure));
    if request.arrive_by {
        assert!(journey.arrival <= request.time);
    } else {
        assert!(journey.departure >= request.time);
    }
    let mut last: Option<&Leg> = None;
    let mut walk = 0;
    for leg in legs {
        if leg.mode == "walk" {
            walk = leg.arrival - leg.departure;
            continue;
        }
        check_ride(state, leg);
        if let Some(before) = last {
            let margin = leg.departure - before.arrival - walk;
            let is_train = before.mode == "train" || leg.mode == "train";
            let stop = |place: &Option<String>| {
                let index = t.find_stop(place.as_ref().unwrap()).unwrap();
                t.stops[index as usize]
            };
            let (a, b) = (stop(&before.to.stop_id), stop(&leg.from.stop_id));
            let wanted = match (a.parent == b.parent && a.parent != u32::MAX, b.change) {
                (true, change) if change > 0 => i64::from(change),
                _ if is_train => 240,
                _ => 60,
            };
            assert!(margin >= wanted, "{margin} s to change, {wanted} wanted");
        }
        walk = 0;
        last = Some(leg);
    }
    let mut order: Vec<&str> = Vec::new();
    for id in legs.iter().filter_map(|l| l.carrier_id.as_deref()) {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    assert_eq!(journey.carriers, order);
}

fn modes(journeys: &[Itinerary]) -> HashSet<&'static str> {
    journeys.iter().flat_map(|j| &j.legs).map(|l| l.mode).collect()
}

#[test]
fn journeys_combine_the_carriers() {
    let Some(t) = network() else { return };
    let state = engine(&t).refresh(NOW);
    let mut scratch = scratch(&t);
    let trips = [
        (NAMUR, ATOMIUM, vec!["sncb", "stib"], vec!["train", "metro"]),
        (GHENT, ANTWERP, vec!["delijn", "sncb"], vec!["train"]),
        (CHARLEROI, ETTERBEEK, vec!["tec", "sncb", "stib"], vec!["train", "metro"]),
    ];
    for (from, to, carriers, wanted) in trips {
        for (time, arrive_by) in [(NOW, false), (NOW + 4 * 3_600, true)] {
            let request = request(from, to, time, arrive_by);
            let found = plan(&state, &request, &mut scratch);
            assert!(!found.is_empty());
            found.iter().for_each(|journey| check(&state, journey, &request));
            let combined = found
                .iter()
                .any(|j| carriers.iter().all(|c| j.carriers.contains(&(*c).to_owned())));
            assert!(combined, "{:?}", found.iter().map(|j| &j.carriers).collect::<Vec<_>>());
            assert!(wanted.iter().all(|mode| modes(&found).contains(mode)));
            let legs = || found.iter().flat_map(|j| &j.legs);
            let trains = || legs().filter(|l| l.mode == "train");
            assert!(trains().all(|l| l.shape.is_none()), "the SNCB publishes no shape");
            assert!(trains().any(|l| l.from.platform.is_some()));
            assert!(legs().filter(|l| l.mode == "metro").all(|l| l.shape.is_some()));
        }
    }
}

#[test]
fn journeys_keep_to_the_wanted_carriers_and_kinds() {
    let Some(t) = network() else { return };
    let state = engine(&t).refresh(NOW);
    let mut scratch = scratch(&t);
    let mut ask = |carriers: &[&str], kinds: &[&str]| {
        let own = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let registry: Registry = bus_backend::testing::carriers();
        let selection = Selection::new(&registry, &own(carriers), &own(kinds)).unwrap();
        let request = Request { selection, ..request(NAMUR, ATOMIUM, NOW, false) };
        let found = plan(&state, &request, &mut scratch);
        found.iter().for_each(|journey| check(&state, journey, &request));
        found
    };
    let buses = ask(&[], &["bus"]);
    assert!(!buses.is_empty() && modes(&buses).iter().all(|m| ["bus", "walk"].contains(m)));
    let two = ask(&["sncb", "stib"], &[]);
    assert!(!two.is_empty());
    assert!(two.iter().flat_map(|j| &j.carriers).all(|c| c == "sncb" || c == "stib"));
    assert!(ask(&["delijn"], &["train"]).is_empty());
}

/// Run by hand: `cargo test --release --test real_network -- --ignored --nocapture`
#[test]
#[ignore = "a measure, not a check"]
fn latency_across_the_country() {
    const CENTRES: [(f64, f64); 12] = [
        (50.8467, 4.3525),
        (51.2194, 4.4025),
        (51.0543, 3.7174),
        (50.4108, 4.4446),
        (50.6326, 5.5797),
        (50.4674, 4.8720),
        (50.8798, 4.7005),
        (51.2093, 3.2247),
        (50.4542, 3.9567),
        (50.9307, 5.3325),
        (50.6056, 3.3880),
        (49.6833, 5.8167),
    ];
    let Some(t) = network() else { return };
    println!("{} MB in memory", t.memory() / 1_000_000);
    let state = engine(&t).refresh(NOW);
    let mut scratch = scratch(&t);
    for (name, across) in [("across the country", true), ("inside a city", false)] {
        let mut times = Vec::new();
        for (i, from) in CENTRES.iter().enumerate() {
            for (j, to) in CENTRES.iter().enumerate() {
                if across == (i == j) {
                    continue;
                }
                let shift = if across { 0.0 } else { 0.03 };
                let to = (to.0 + shift, to.1 + shift);
                for (time, arrive_by) in [(NOW, false), (NOW + 5 * 3_600, true)] {
                    let request = request(*from, to, time, arrive_by);
                    let started = std::time::Instant::now();
                    let found = plan(&state, &request, &mut scratch);
                    times.push((started.elapsed().as_micros() / 100, found.len(), i, j));
                }
            }
        }
        times.sort_unstable();
        let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize].0 as f64 / 10.0;
        println!(
            "{name}: {} plans, median {} ms, 95 % {} ms, worst {} ms",
            times.len(),
            at(0.5),
            at(0.95),
            at(1.0)
        );
    }
}
