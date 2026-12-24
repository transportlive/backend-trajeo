use super::*;
use crate::carriers::tec::model::IMPORT;

#[test]
fn timestamps_in_all_known_forms() {
    let parse = |text: &str| serde_json::from_str::<Timestamp>(text).unwrap().0;
    assert_eq!(parse("1798052218"), 1_798_052_218);
    assert_eq!(parse(r#"{"low":1798052218,"high":0,"unsigned":true}"#), 1_798_052_218);
    // Beyond 2^31, JavaScript shows the low half as negative.
    assert_eq!(parse(r#"{"low":-1,"high":0,"unsigned":true}"#), 4_294_967_295);
    assert_eq!(parse(r#"{"low":1,"high":1}"#), 4_294_967_297);
    assert_eq!(parse(r#""12""#), 12);
    assert_eq!(parse("null"), 0);
}

#[test]
fn vehicle_without_its_identifier() {
    let json = br#"{"header":{"timestamp":100},"entity":[
      {"id":"rv:tec:V1-2","vehicle":{"trip":{"tripId":"gt:tec:7-A","startDate":"20261223","routeId":"gr:tec:H1-2"},
        "position":{"latitude":50.5,"longitude":4.2,"bearing":365,"speed":36},"currentStopSequence":4,"currentStatus":1,
        "timestamp":{"low":90,"high":0,"unsigned":true},"vehicle":{"id":"V1-2"}}},
      {"vehicle":{"trip":{"tripId":"gt:tec:8-A","startDate":"20261223"},"position":{"latitude":0,"longitude":0}}},
      {"vehicle":{"trip":{"tripId":"gt:tec:9-A","startDate":""},"position":{"latitude":50.5,"longitude":4.2}}}]}"#;
    let parsed = vehicles(json, &IMPORT.naming).unwrap();
    assert_eq!(parsed.items.len(), 1);
    let v = &parsed.items[0];
    assert_eq!((v.trip_id.as_str(), v.route_id.as_str()), ("tec:7-A", "tec:H1-2"));
    assert_eq!((v.speed_kmh, v.bearing, v.time, v.stopped), (Some(36), Some(5), 90, true));
    assert!(!format!("{v:?}").contains("V1"));
}

#[test]
fn trip_update_levels_are_not_mixed_up() {
    let json = br#"{"header":{"timestamp":100},"entity":[
      {"tripUpdate":{"trip":{"tripId":"gt:tec:7-A","startDate":"20261223","startTime":"05:53:00","scheduleRelationship":3}}},
      {"tripUpdate":{"trip":{"tripId":"gt:tec:8-A","startDate":"20261224"},"stopTimeUpdate":[
        {"stopSequence":1,"scheduleRelationship":0,"arrival":{"time":50,"delay":60}},
        {"stopSequence":2,"scheduleRelationship":1},
        {"stopSequence":3,"scheduleRelationship":2},
        {"stopSequence":4,"scheduleRelationship":0,"departure":{"time":90,"delay":99999}}]}}]}"#;
    let parsed = trip_updates(json, &IMPORT.naming, false).unwrap();
    assert!(parsed.items[0].cancelled);
    let second = &parsed.items[1];
    assert!(!second.cancelled);
    assert_eq!(second.skipped, vec![2]);
    assert_eq!(second.observations, vec![Observation { sequence: 1, delay: 60, time: 50 }]);
}

#[test]
fn alert_periods_and_languages() {
    let json = br#"{"header":{"timestamp":100},"entity":[{"id":"rs:tec:x","alert":{
      "activePeriod":[{"start":50,"end":7258114800}],
      "informedEntity":[{"routeId":"gr:tec:H1-2","stopId":"gs:tec:S1"},{"routeId":"gr:tec:H1-2","stopId":"gs:tec:S2"}],
      "headerText":{"translation":[{"language":"fr","text":"D\u00e9viation"},{"language":"nl","text":"Omleiding"}]}}}]}"#;
    let parsed = alerts(json, &IMPORT.naming).unwrap();
    let alert = &parsed.items[0];
    assert_eq!(alert.periods, vec![(Some(50), None)]);
    assert!(alert.is_active(60) && !alert.is_active(40) && alert.is_upcoming(40));
    assert_eq!((alert.routes.len(), alert.stops.len()), (1, 2));
    assert_eq!((alert.header.get("nl"), alert.header.get("de")), ("Omleiding", "Déviation"));
}
