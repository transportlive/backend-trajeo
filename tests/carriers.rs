//! Several carriers together. The second one only exists here: what it takes to
//! add a carrier is its own description and a place in the registry.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::io::Write;
use std::time::Duration;

use anyhow::{Result, bail};
use bus_backend::carriers::merge::merge;
use bus_backend::carriers::model::{
    Capabilities, Context, FeedKind, FeedSpec, Profile, Realtime, TicketInfo,
};
use bus_backend::carriers::{Carrier, Decoder, Registry, gtfs_rt, tec};
use bus_backend::core::clock::Clock;
use bus_backend::core::text::is_deceptive;
use bus_backend::testing::{DAY, fixture};
use bus_backend::timetable::Timetable;
use bus_backend::timetable::build::{Import, Limits, build, whole};
use bus_backend::timetable::days::DayCache;
use bus_backend::timetable::naming::{Naming, TripIds};
use common::{Bench, now};
use serde_json::{Value, json};

struct Hills;

static PROFILE: Profile = Profile {
    id: "hills",
    name: "Hills Railway",
    short_name: "Hills",
    color: "123456",
    text_color: "FFFFFF",
    region: "Nowhere",
    kinds: &["train"],
    website: "https://hills.example.org/",
    languages: &["en"],
    capabilities: Capabilities {
        measured_positions: false,
        delays: true,
        alerts: false,
        crowding: false,
        body: false,
    },
    credit: "Source: Hills",
    data_url: "https://data.example.org/",
    license: "CC0",
    archive_path: "hills/static",
};

static FEEDS: [FeedSpec; 1] = [FeedSpec {
    kind: FeedKind::TripUpdates,
    path: "hills/updates",
    period: 90,
    max_bytes: 1 << 20,
    samples: "trip-updates",
    dated: true,
}];

const NAMING: Naming = Naming { carrier: "hills", feed: "hills", trip_ids: TripIds::Text };

impl Carrier for Hills {
    fn profile(&self) -> &'static Profile {
        &PROFILE
    }

    fn import(&self) -> Import {
        let limits = Limits { file_bytes: 1_000_000, rows: 10_000 };
        Import { naming: NAMING, limits, clean_name: str::to_owned, platform: whole, tracks: None }
    }

    fn feeds(&self) -> &'static [FeedSpec] {
        &FEEDS
    }

    fn decoder(&self) -> Box<dyn Decoder> {
        Box::new(Self)
    }

    fn tickets(&self) -> TicketInfo {
        TicketInfo::Website(PROFILE.website)
    }
}

impl Decoder for Hills {
    fn decode(&mut self, kind: FeedKind, bytes: &[u8], _: &Context) -> Result<Realtime> {
        match kind {
            FeedKind::TripUpdates => {
                Ok(Realtime::TripUpdates(gtfs_rt::trip_updates(bytes, &NAMING, true)?))
            }
            _ => bail!("not published"),
        }
    }
}

/// Trains from a station 40 m away from the last stop of the line R2 (a bus is
/// there at 08:47) to a town in the north. No shapes.
fn trains() -> HashMap<&'static str, String> {
    let mut times = String::from("trip_id,stop_id,stop_sequence,arrival_time,departure_time\n");
    let mut trips = String::from("trip_id,route_id,service_id,trip_headsign\n");
    // The second one leaves too soon after the bus.
    for (trip, start, end) in
        [("T1", "08:00", "08:15"), ("T2", "08:51", "09:06"), ("T3", "08:57", "09:12")]
    {
        trips += &format!("{trip},IC,all,Summit\n");
        times +=
            &format!("{trip},Low_1,1,{start}:00,{start}:00\n{trip},Top_2,2,{end}:00,{end}:00\n");
    }
    HashMap::from([
        ("routes.txt", "route_id,route_short_name,route_type\nIC,IC,2\n".to_owned()),
        (
            "stops.txt",
            "stop_id,stop_name,stop_lat,stop_lon,location_type,parent_station,platform_code\n\
             Low,Lowlands,50.0503,4.02,1,,\nLow_1,Lowlands,50.0503,4.02,0,Low,1\n\
             Top,Summit,50.2,4.02,1,,\nTop_2,Summit,50.2,4.02,0,Top,2\n"
                .to_owned(),
        ),
        ("calendar_dates.txt", "service_id,date,exception_type\nall,20261223,1\n".to_owned()),
        ("trips.txt", trips),
        ("stop_times.txt", times),
    ])
}

/// The names of an archive are cleaned once, where they enter, for every output.
#[test]
fn names_of_an_archive_show_what_they_hold() {
    let mut files = trains();
    let hide = |files: &mut HashMap<&str, String>, file: &str, from: &str, to: &str| {
        let text = files.get_mut(file).unwrap();
        assert!(text.contains(from), "{from}");
        *text = text.replace(from, to);
    };
    hide(&mut files, "stops.txt", ",Lowlands,", ",Low\u{202e}lands\u{200b},");
    hide(&mut files, "trips.txt", ",Summit", ",\u{2066}Sum\u{0}mit");
    hide(&mut files, "routes.txt", "IC,IC,", "IC,I\u{202d}C,");
    let t = build(&mut files, &Hills.import(), None).unwrap().0;
    let names: Vec<&str> = (0..t.strings.ends.len() as u32).map(|index| t.text(index)).collect();
    for name in ["Lowlands", "Summit", "IC"] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
    assert!(!names.iter().any(|name| name.contains(is_deceptive)), "{names:?}");
}

fn network() -> Timetable {
    let part = |mut files, import: &Import| build(&mut files, import, None).unwrap().0;
    merge(vec![part(fixture(), &tec::Tec.import()), part(trains(), &Hills.import())], DAY).unwrap()
}

/// The first train is two minutes late. `age` = seconds since the feed of the
/// trains was made.
fn bench(age: i64) -> Bench {
    let carriers = Registry::of(vec![&tec::Tec, &Hills]);
    let mut bench = Bench::of(&[], Clock::Fixed(now()), network(), carriers);
    let feed = json!({"header": {"timestamp": now() - age}, "entity": [{"id": "1", "tripUpdate": {
        "trip": {"tripId": "T1", "startDate": "20261223", "scheduleRelationship": 0},
        "stopTimeUpdate": [
            {"stopSequence": 1, "stopId": "Low_1", "departure": {"delay": 120, "time": now() - 60}},
            {"stopSequence": 2, "stopId": "Top_2", "arrival": {"delay": 120, "time": now() + 840}},
        ],
    }}]});
    let timetable = bench.app.state().timetable.clone();
    let context = Context { timetable: &timetable, days: &DayCache::default(), now: now() };
    let feed = Hills.decode(FeedKind::TripUpdates, feed.to_string().as_bytes(), &context).unwrap();
    bench.engine.apply("hills", feed);
    bench.populate()
}

#[tokio::test]
async fn a_new_carrier_is_a_description_and_a_line_in_the_registry() {
    let bench = bench(10);
    let list = bench.get("/v1/carriers").await.expect(200);
    let hills = &list["items"][1];
    assert_eq!((&hills["id"], &hills["available"]), (&json!("hills"), &json!(true)));
    assert_eq!(hills["capabilities"]["positions"], "estimated");
    let tickets = bench.get("/v1/carriers/hills/tickets").await.expect(200);
    assert_eq!(tickets["products"], json!([]), "no invented price");
    assert!(tickets.to_string().contains(PROFILE.website));

    let routes = bench.get("/v1/routes?carriers=hills").await.expect(200);
    assert_eq!(routes["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&routes["items"][0]["kind"], &routes["items"][0]["carrierId"]),
        (&json!("train"), &json!("hills"))
    );
    let route = bench.get("/v1/routes/hills:IC").await.expect(200);
    let way = &route["directions"][0];
    assert_eq!(way.get("shape"), Some(&Value::Null), "the app joins the stops");
    assert_eq!(way["stops"].as_array().unwrap().len(), 2);

    let found = bench.get("/v1/search?q=lowlands").await.expect(200);
    let stop = &found["stops"][0];
    assert_eq!((&stop["carrierId"], &stop["kinds"]), (&json!("hills"), &json!(["train"])));

    let live = bench.get("/v1/vehicles?carriers=hills").await.expect(200);
    let items = live["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "only the train reported by the operator");
    let train = &items[0];
    assert_eq!((&train["tripId"], &train["estimated"]), (&json!("hills:T1"), &json!(true)));
    assert_eq!((&train["delay"], &train["speedKmh"]), (&json!(120), &Value::Null));
    // One minute of fifteen after the real departure at 08:02.
    let lat = train["lat"].as_f64().unwrap();
    assert!((50.055..50.065).contains(&lat), "{lat}");
    // Not recorded: nobody measured it.
    let recorded = bus_backend::modules::carriers::service::measured(&bench.app);
    assert_eq!(recorded, ["tec"]);
    for path in ["/v1/routes?carriers=other", "/v1/vehicles?kinds=boat", "/v1/carriers/other"] {
        assert!(bench.get(path).await.status.is_client_error(), "{path}");
    }
}

#[tokio::test]
async fn a_journey_changes_from_one_carrier_to_the_other() {
    let bench = bench(10);
    let body = json!({"from": {"lat": 50.001, "lon": 4.02}, "to": {"lat": 50.2, "lon": 4.02}, "time": now()});
    let plan = bench.post("/v1/plan", body.clone()).await.expect(200);
    let journey = &plan["itineraries"][0];
    assert_eq!(journey["carriers"], json!(["tec", "hills"]));
    let legs = journey["legs"].as_array().unwrap();
    let modes: Vec<_> = legs.iter().map(|l| l["mode"].as_str().unwrap()).collect();
    assert_eq!(modes, ["walk", "bus", "walk", "train", "walk"]);
    let train = &legs[3];
    assert_eq!(train["tripId"], "hills:T3", "nobody can run to the one of 08:51");
    assert_eq!((&train["from"]["platform"], &train["to"]["platform"]), (&json!("1"), &json!("2")));
    assert_eq!((train.get("shape"), &train["carrierId"]), (Some(&Value::Null), &json!("hills")));
    assert!(legs[1]["shape"].is_string());

    let only = |field: &str, value: &str| {
        let mut body = body.clone();
        body[field] = json!([value]);
        body
    };
    let buses = bench.post("/v1/plan", only("carriers", "tec")).await.expect(200);
    assert_eq!(buses["itineraries"], json!([]));
    let trains = bench.post("/v1/plan", only("kinds", "train")).await.expect(200);
    assert_eq!(trains["itineraries"], json!([]), "the station is too far to walk");
    assert_eq!(bench.post("/v1/plan", only("carriers", "x")).await.status, 400);
}

#[tokio::test]
async fn a_silent_carrier_does_not_make_the_others_old() {
    let bench = bench(4_000);
    let list = bench.get("/v1/vehicles").await.expect(200);
    assert_eq!(list["feedTime"], now());
    let items = list["items"].as_array().unwrap();
    assert!(items.len() == 2 && items.iter().all(|v| v["carrierId"] == "tec"));
    assert!(items.iter().all(|v| v["stale"] == false));
    assert_eq!(bench.get("/readyz").await.status, 200);
    let fresh = async |id: &str| {
        let status = bench.get(&format!("/v1/carriers/{id}")).await.expect(200);
        status["feeds"][0]["fresh"].clone()
    };
    assert_eq!((fresh("tec").await, fresh("hills").await), (json!(true), json!(false)));
    // Its timetable is still of use.
    let list = bench.get("/v1/stops/hills:Low_1/departures").await.expect(200);
    assert_eq!(list["items"][0]["source"], "timetable");
}

/// The real program, with one good archive, one damaged and two missing.
#[test]
fn a_damaged_archive_leaves_the_other_carriers_on_the_road() {
    let dir = tempfile::tempdir().unwrap();
    let folder = |carrier: &str| {
        let path = dir.path().join("carriers").join(carrier);
        std::fs::create_dir_all(path.join("replay")).unwrap();
        path
    };
    let mut zip =
        zip::ZipWriter::new(std::fs::File::create(folder("tec").join("gtfs.zip")).unwrap());
    for (name, text) in fixture() {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    std::fs::write(folder("stib").join("gtfs.zip"), "not an archive").unwrap();
    let feed = json!({"header": {"timestamp": now()}, "entity": [{"id": "1", "vehicle": {
        "trip": {"tripId": "gt:tec:1-A", "routeId": "gr:tec:R1", "startDate": "20261223"},
        "position": {"latitude": 50.0, "longitude": 4.014}, "timestamp": now()}}]});
    std::fs::write(folder("tec").join("replay/vehicles-00.json"), feed.to_string()).unwrap();

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut server = std::process::Command::new(env!("CARGO_BIN_EXE_bus-backend"))
        .env("DATA_DIR", dir.path().join("data"))
        .env("CARRIERS_DIR", dir.path().join("carriers"))
        .env("FEED_MODE", "replay")
        .env("LISTEN", format!("127.0.0.1:{port}"))
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let ask = |path: &str| -> Option<Value> {
        use std::io::Read;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        write!(stream, "GET {path} HTTP/1.0\r\nHost: localhost\r\n\r\n").ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).ok()?;
        serde_json::from_str(answer.split_once("\r\n\r\n")?.1).ok()
    };
    let mut seen = None;
    for _ in 0..200 {
        seen = ask("/v1/vehicles").filter(|v| v["items"].as_array().is_some_and(|i| !i.is_empty()));
        if seen.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let carriers = ask("/v1/carriers");
    server.kill().unwrap();
    server.wait().unwrap();
    assert_eq!(seen.expect("a bus")["items"][0]["carrierId"], "tec");
    let carriers = carriers.unwrap();
    let available: Vec<_> =
        carriers["items"].as_array().unwrap().iter().map(|c| &c["available"]).collect();
    assert_eq!(available, [&json!(true), &json!(false), &json!(false), &json!(false)]);
}
