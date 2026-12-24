use super::*;
use crate::core::geo::Point5;
use crate::core::time::service_origin;
use crate::modules::vehicles::model::Outlook;
use crate::testing::{DAY, carriers, line_timetable};

fn raw(trip: &str, lon: f64, clock: i64) -> RawVehicle {
    RawVehicle {
        trip_id: trip.into(),
        route_id: "tec:R1".into(),
        day: DAY,
        point: Point5::from_degrees(50.0, lon),
        bearing: Some(90),
        speed_kmh: Some(30),
        sequence: None,
        stopped: false,
        time: service_origin(DAY) + 8 * 3600 + clock,
        ..RawVehicle::default()
    }
}

fn engine() -> Engine {
    Engine::new(Arc::new(line_timetable()), Arc::default(), &carriers())
}

fn at(clock: i64) -> i64 {
    service_origin(DAY) + 8 * 3600 + clock
}

#[test]
fn deltas_carry_only_what_changed() {
    let mut engine = engine();
    engine.set_vehicles("tec", at(60), vec![raw("tec:1-A", 4.005, 60), raw("tec:2-A", 4.005, 60)]);
    let first = engine.refresh(at(60));
    assert_eq!(first.full_snapshot[0][2], 2);
    assert_eq!(first.full_delta[0][2], 2);
    // One bus moves, the other is unchanged.
    engine.set_vehicles("tec", at(75), vec![raw("tec:1-A", 4.006, 75), raw("tec:2-A", 4.005, 60)]);
    let second = engine.refresh(at(75));
    assert_eq!((second.full_delta[0][2], second.full_delta[0][4]), (1, 0));
    // Then the first leaves the feed.
    engine.set_vehicles("tec", at(90), vec![raw("tec:2-A", 4.005, 60)]);
    let third = engine.refresh(at(90));
    assert_eq!((third.full_delta[0][2], third.full_delta[0][4]), (0, 1));
    assert_eq!(third.vehicles.len(), 1);
}

#[test]
fn stale_then_dropped() {
    let mut engine = engine();
    engine.set_vehicles("tec", at(60), vec![raw("tec:1-A", 4.005, 60)]);
    assert!(!engine.refresh(at(100)).vehicles[0].stale);
    assert!(engine.refresh(at(130)).vehicles[0].stale);
    assert!(engine.refresh(at(400)).vehicles.is_empty());
}

/// A carrier read slowly keeps its vehicles until the next reading, shown as old,
/// and never past the age at which the apps hide them.
#[test]
fn a_slow_pace_does_not_empty_the_map_between_two_readings() {
    for (period, stale_after, drop_after) in
        [(1, 60, 300), (15, 60, 300), (60, 150, 300), (400, 180, 460), (i64::MAX, 180, 600)]
    {
        let mut engine = engine();
        engine.feeds("tec").set_period(period);
        engine.set_vehicles("tec", at(0), vec![raw("tec:1-A", 4.005, 0)]);
        assert!(!engine.refresh(at(stale_after)).vehicles[0].stale, "{period}");
        assert!(engine.refresh(at(stale_after + 1)).vehicles[0].stale, "{period}");
        assert_eq!(engine.refresh(at(drop_after)).vehicles.len(), 1, "{period}");
        assert!(engine.refresh(at(drop_after + 1)).vehicles.is_empty(), "{period}");
    }
}

#[test]
fn outlook_uses_position_then_known_delay() {
    let mut engine = engine();
    // At 08:05 half way between the 08:02 and 08:04 stops: 2 min late.
    engine.set_vehicles("tec", at(300), vec![raw("tec:1-A", 4.015, 300)]);
    engine.set_updates(
        "tec",
        at(300),
        vec![RawTripUpdate {
            trip_id: "tec:2-A".into(),
            day: DAY,
            cancelled: false,
            observations: vec![crate::carriers::model::Observation {
                sequence: 1,
                delay: 90,
                time: at(290),
            }],
            skipped: vec![3],
            ..RawTripUpdate::default()
        }],
    );
    let state = engine.refresh(at(300));
    let trip = state.timetable.find_trip("tec:1-A").unwrap();
    assert_eq!(state.outlook(trip, DAY, 1), Outlook::Passed);
    let Outlook::Delay(delay) = state.outlook(trip, DAY, 3) else { panic!() };
    assert!((delay - 120).abs() <= 1);
    let other = state.timetable.find_trip("tec:2-A").unwrap();
    assert_eq!(state.outlook(other, DAY, 0), Outlook::Passed);
    assert_eq!(state.outlook(other, DAY, 2), Outlook::Delay(90));
    assert!(state.is_skipped(other, DAY, 2));
    // No basis at all.
    assert_eq!(state.outlook(other, DAY + 1, 2), Outlook::Unknown);
}

#[test]
fn repeated_trip_is_cancelled_only_if_all_entries_agree() {
    let mut engine = engine();
    let update = |cancelled| RawTripUpdate {
        trip_id: "tec:1-A".into(),
        day: DAY,
        cancelled,
        observations: vec![],
        skipped: vec![],
        ..RawTripUpdate::default()
    };
    let trip = engine.timetable.find_trip("tec:1-A").unwrap();
    engine.set_updates("tec", at(0), vec![update(true), update(true)]);
    assert!(engine.refresh(at(0)).is_cancelled(trip, DAY));
    engine.set_updates("tec", at(0), vec![update(true), update(false)]);
    assert!(!engine.refresh(at(0)).is_cancelled(trip, DAY));
}

#[test]
fn a_prediction_does_not_bring_back_the_stops_already_served() {
    let mut engine = engine();
    let seen = |sequence, clock| crate::carriers::model::Observation {
        sequence,
        delay: 60,
        time: at(clock),
    };
    // Seen at the first two stops, and predicted at the third one.
    engine.set_updates(
        "tec",
        at(200),
        vec![RawTripUpdate {
            trip_id: "tec:1-A".into(),
            day: DAY,
            cancelled: false,
            observations: vec![seen(1, 60), seen(2, 180), seen(3, 300)],
            skipped: vec![],
            ..RawTripUpdate::default()
        }],
    );
    engine.set_vehicles("tec", at(200), vec![]);
    let state = engine.refresh(at(200));
    let trip = state.timetable.find_trip("tec:1-A").unwrap();
    assert_eq!(state.outlook(trip, DAY, 0), Outlook::Passed);
    assert_eq!(state.outlook(trip, DAY, 1), Outlook::Passed);
    assert_eq!(state.outlook(trip, DAY, 2), Outlook::Delay(60));
    assert_eq!(state.outlook(trip, DAY, 3), Outlook::Delay(60));
}

#[test]
fn a_trip_not_begun_is_never_predicted_early() {
    let mut engine = engine();
    engine.set_updates(
        "tec",
        at(-600),
        vec![RawTripUpdate {
            trip_id: "tec:1-A".into(),
            day: DAY,
            cancelled: false,
            observations: vec![crate::carriers::model::Observation {
                sequence: 3,
                delay: -1_740,
                time: at(-100),
            }],
            skipped: vec![],
            ..RawTripUpdate::default()
        }],
    );
    engine.set_vehicles("tec", at(-600), vec![]);
    let state = engine.refresh(at(-600));
    let trip = state.timetable.find_trip("tec:1-A").unwrap();
    assert_eq!(state.outlook(trip, DAY, 1), Outlook::Delay(0));
}

/// A wrong clock or a wrong day must neither stay on the map nor in the memory.
#[test]
fn a_vehicle_of_another_day_is_left_out() {
    let mut engine = engine();
    let seen = |engine: &mut Engine, day, clock| {
        engine.set_vehicles("tec", at(0), vec![RawVehicle { day, ..raw("tec:1-A", 4.01, clock) }]);
        engine.refresh(at(0)).vehicles.len()
    };
    assert_eq!(seen(&mut engine, DAY, 0), 1);
    assert_eq!(seen(&mut engine, DAY, 200), 1, "the clock of the operator may be ahead");
    assert_eq!(seen(&mut engine, DAY, 400), 0);
    assert_eq!(seen(&mut engine, DAY + 400, 0), 0);
    assert_eq!(seen(&mut engine, DAY - 2, 0), 0);
}

#[test]
fn an_operator_cannot_fill_the_memory_with_words() {
    use crate::carriers::model::{Alert, Localized, Passage};
    let mut engine = engine();
    let passage =
        |time| Passage { stop_id: "tec:B".into(), route_id: "tec:R1".into(), time, measured: true };
    engine.set_passages("tec", at(0), (0..5_000).map(passage).collect());
    let alert = Alert {
        header: Localized([("fr".to_owned(), "x".repeat(100_000))].into()),
        routes: vec!["tec:R1".into(); 10_000],
        ..Alert::default()
    };
    engine.set_alerts("tec", at(0), vec![alert]);
    let state = engine.refresh(at(0));
    let announced: Vec<usize> = state.passages.values().map(|list| list.len()).collect();
    assert_eq!(announced, [MAX_ANNOUNCED]);
    assert_eq!(state.alerts[0].header.0[0].1.len(), 4_000);
    assert!(state.alerts[0].routes.len() <= 2_000);
}
