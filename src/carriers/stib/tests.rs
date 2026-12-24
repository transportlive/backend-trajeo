use std::collections::HashMap;

use super::service::StibFeeds;
use super::*;
use crate::carriers::merge::merge;
use crate::carriers::model::{RawVehicle, TripLink};
use crate::core::time::service_origin;
use crate::testing::DAY;
use crate::timetable::Timetable;
use crate::timetable::build::build;
use crate::timetable::days::DayCache;

/// Line 71 runs east along 50.8 N, 700 m between its stops: 1 to 4. Another
/// variant ends at 3. The way back goes through 11 to 14. Stops 2 and 2F share a
/// number.
fn timetable() -> Timetable {
    let mut times = String::from("trip_id,stop_id,stop_sequence,arrival_time,departure_time\n");
    let mut trips = String::from("trip_id,route_id,service_id,direction_id,trip_headsign\n");
    let ways: [(u64, u8, &[&str]); 3] = [
        (10, 0, &["0001", "2F", "0003", "0004"]),
        (20, 0, &["0001", "2F", "0003"]),
        (30, 1, &["14", "13", "12", "11"]),
    ];
    for (number, direction, stops) in ways {
        for hour in 7..10 {
            // Longer than 32 bits.
            let trip = 133_342_845_335_284_000 + number * 100 + hour;
            trips += &format!("{trip},4,all,{direction},DELTA\n");
            for (at, stop) in stops.iter().enumerate() {
                let time = format!("{hour:02}:{:02}:00", at * 2);
                times += &format!("{trip},{stop},{},{time},{time}\n", at + 1);
            }
        }
    }
    let stop = |id: &str, at: f64| format!("{id},GARE DE L'OUEST,50.8,{}\n", 4.3 + 0.01 * at);
    let stops: String = ["0001", "2F", "0003", "0004"]
        .iter()
        .zip([0.0, 1.0, 2.0, 3.0])
        .map(|(id, at)| stop(id, at))
        .collect();
    let back: String = ["11", "12", "13", "14", "2"]
        .iter()
        .zip([0.0, 1.0, 2.0, 3.0, 9.0])
        .map(|(id, at)| stop(id, at))
        .collect();
    let mut files = HashMap::from([
        ("routes.txt", "route_id,route_short_name,route_type\n4,71,3\n".to_owned()),
        ("stops.txt", format!("stop_id,stop_name,stop_lat,stop_lon\n{stops}{back}")),
        ("calendar_dates.txt", "service_id,date,exception_type\nall,20261223,1\n".to_owned()),
        ("trips.txt", trips),
        ("stop_times.txt", times),
    ]);
    merge(vec![build(&mut files, &Stib.import(), None).unwrap().0], DAY).unwrap()
}

struct Bench {
    t: Timetable,
    days: DayCache,
    feeds: StibFeeds,
}

fn bench() -> Bench {
    Bench { t: timetable(), days: DayCache::default(), feeds: StibFeeds::default() }
}

/// 08:00 and some seconds.
fn at(seconds: i64) -> i64 {
    service_origin(DAY) + 8 * 3_600 + seconds
}

impl Bench {
    fn read(&mut self, kind: FeedKind, body: &str, now: i64) -> Result<Realtime> {
        let context = Context { timetable: &self.t, days: &self.days, now };
        self.feeds.decode(kind, body.as_bytes(), &context)
    }

    fn vehicles(&mut self, now: i64, items: &[(&str, u32, &str)]) -> Vec<RawVehicle> {
        let list: Vec<_> = items
            .iter()
            .map(|(point, meters, end)| {
                serde_json::json!({"directionId": end, "distanceFromPoint": meters, "pointId": point})
            })
            .collect();
        let cell = serde_json::to_string(&list).unwrap();
        let body = serde_json::json!({"results": [{"lineid": "71", "vehiclepositions": cell}]});
        match self.read(FeedKind::Positions, &body.to_string(), now).unwrap() {
            Realtime::Positions(feed) => feed.items,
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn vehicles_are_placed_on_the_right_variant() {
    let mut bench = bench();
    let found = bench.vehicles(at(150), &[("2", 350, "4"), ("1", 0, "3"), ("12", 100, "11")]);
    assert_eq!(found.len(), 3);
    let by_lon = |lon: i32| found.iter().find(|v| (v.point.lon - lon).abs() < 20).unwrap();
    // Half way between 2 (4.31) and 3 (4.32).
    let first = by_lon(431_498);
    assert_eq!((first.sequence, first.bearing, first.stopped), (Some(3), Some(90), false));
    assert_eq!(first.route_id, "stib:4");
    let TripLink::Guessed(Some(trip)) = &first.link else { panic!("{:?}", first.link) };
    assert_eq!(trip, "stib:133342845335285008", "the one of 08:00, all its digits kept");
    // At the stop.
    let second = by_lon(430_000);
    assert!(second.stopped && second.sequence == Some(1));
    // The other way.
    assert_eq!(by_lon(430_858).bearing, Some(270));
    assert!(found.iter().all(|v| v.trip_id.starts_with("stib:~") && v.speed_kmh.is_none()));
}

#[test]
fn a_vehicle_keeps_its_key_while_it_moves() {
    let mut bench = bench();
    let first = bench.vehicles(at(0), &[("1", 100, "4"), ("3", 0, "4")]);
    let next = bench.vehicles(at(20), &[("1", 220, "4"), ("3", 90, "4")]);
    let keys = |list: &[RawVehicle]| list.iter().map(|v| v.trip_id.clone()).collect::<Vec<_>>();
    assert_eq!(keys(&first), keys(&next));
    // The second one ends its trip, a third one begins behind the first.
    let last = bench.vehicles(at(40), &[("1", 0, "4"), ("1", 350, "4")]);
    assert!(!keys(&first).contains(&last[0].trip_id));
    assert_eq!(last[1].trip_id, first[0].trip_id);
    // Absent for too long: nobody knows if it is the same.
    let much_later = bench.vehicles(at(900), &[("1", 400, "4")]);
    assert!(!keys(&last).contains(&much_later[0].trip_id));
}

#[test]
fn waiting_times_say_what_they_are_worth() {
    let mut bench = bench();
    let cell = r#"[
        {"destination":{"fr":"DELTA","nl":"DELTA"},"expectedArrivalTime":"2026-12-23T08:05:00+01:00","lineId":"71"},
        {"expectedArrivalTime":"2026-12-23T08:15:00+01:00","message":{"en":"Theoretical time","fr":"Temps théorique"}},
        {"expectedArrivalTime":"2026-12-23T08:20:00+01:00","message":{"en":"Do not embark","fr":"Ne pas embarquer"}},
        {"expectedArrivalTime":"soon"}]"#;
    let row =
        |point: &str| serde_json::json!({"pointid": point, "lineid": "71", "passingtimes": cell});
    let body = serde_json::json!({"results": [row("2"), row("999"), {"pointid": "3"}]}).to_string();
    let Realtime::WaitingTimes(feed) = bench.read(FeedKind::WaitingTimes, &body, at(0)).unwrap()
    else {
        panic!()
    };
    // The other stop with this number is not served by the line.
    let found: Vec<_> =
        feed.items.iter().map(|p| (p.stop_id.as_str(), p.time, p.measured)).collect();
    assert_eq!(found, [("stib:2F", at(300), true), ("stib:2F", at(900), false)]);
    assert_eq!(feed.feed_time, at(0));
}

#[test]
fn messages_become_alerts() {
    let mut bench = bench();
    let row = serde_json::json!({
        "id": "m1", "priority": 0, "type": "Longtext",
        "content": r#"[{"text":[{"fr":"Travaux. Le tram 71 est limité.","nl":"Werken.","en":""}]}]"#,
        "lines": r#"[{"id":"71"},{"id":"unknown"}]"#, "points": r#"[{"id":"0003"}]"#,
    });
    let broken = serde_json::json!({"id": "m2", "content": "[{", "lines": "", "points": ""});
    let body = serde_json::json!({"results": [row, broken]}).to_string();
    let Realtime::Alerts(feed) = bench.read(FeedKind::Alerts, &body, at(0)).unwrap() else {
        panic!()
    };
    assert_eq!(feed.items.len(), 1);
    let alert = &feed.items[0];
    assert_eq!((alert.id.as_str(), alert.carrier), ("stib:m1", "stib"));
    assert_eq!((alert.header.get("fr"), alert.header.get("nl")), ("Travaux", "Werken."));
    assert_eq!(
        (&alert.routes[..], &alert.stops[..]),
        (&["stib:4".to_owned()][..], &["stib:0003".to_owned()][..])
    );
    assert!(alert.is_active(at(0)));
}

/// The feed is not ours: nothing in it may stop the service.
#[test]
fn broken_feeds_are_refused_and_broken_rows_left_out() {
    let mut bench = bench();
    for kind in [FeedKind::Positions, FeedKind::WaitingTimes, FeedKind::Alerts] {
        for body in ["", "{}", "[]", r#"{"statusCode":500}"#, r#"{"results":7}"#, "\u{0}"] {
            assert!(bench.read(kind, body, at(0)).is_err(), "{kind:?} {body}");
        }
        for body in [
            r#"{"results":[]}"#,
            r#"{"results":[null,7,{"lineid":71},{"lineid":"71","vehiclepositions":"[{"}]}"#,
            r#"{"results":[{"lineid":"71","pointid":"2","passingtimes":"{}","content":"7"}]}"#,
        ] {
            assert!(bench.read(kind, body, at(0)).is_ok(), "{kind:?} {body}");
        }
    }
    for (point, meters) in [("2", u32::MAX), ("", 0), ("999", 0)] {
        assert!(bench.vehicles(at(0), &[(point, meters, "4")]).is_empty());
    }
    // As many as one wants, but not all are read.
    let crowd = vec![("2", 10, "4"); 1_000];
    assert_eq!(bench.vehicles(at(0), &crowd).len(), 200);
    // Text in text in text.
    let deep = "[".repeat(100_000);
    let body = serde_json::json!({"results": [{"lineid": "71", "vehiclepositions": deep}]});
    assert!(bench.read(FeedKind::Positions, &body.to_string(), at(0)).is_ok());
    assert!(bench.read(FeedKind::TripUpdates, "{}", at(0)).is_err(), "not published");
}

/// All the pairs of a group are compared: thousands of vehicles on a line would
/// take minutes.
#[test]
fn a_line_with_too_many_vehicles_stays_cheap() {
    let mut bench = bench();
    let one = ("2", 350, "4");
    let started = std::time::Instant::now();
    for turn in 0..4 {
        let found = bench.vehicles(at(150 + 20 * turn), &vec![one; 5_000]);
        assert!(found.len() <= 400, "{}", found.len());
    }
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

/// The same line many times is one line: each row could bring its own thousands.
#[test]
fn a_repeated_line_counts_once() {
    let mut bench = bench();
    let cell = r#"[{\"directionId\":\"4\",\"distanceFromPoint\":350,\"pointId\":\"2\"}]"#;
    let row = format!(r#"{{"lineid":"71","vehiclepositions":"{cell}"}}"#);
    let body = format!(r#"{{"results":[{}]}}"#, vec![row; 300].join(","));
    match bench.read(FeedKind::Positions, &body, at(150)).unwrap() {
        Realtime::Positions(feed) => assert_eq!(feed.items.len(), 1),
        other => panic!("{other:?}"),
    }
}
