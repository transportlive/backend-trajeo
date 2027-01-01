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
    // It says which one it gave.
    let given = ["nl", "de"].map(|l| alert.header.language(l).unwrap());
    assert_eq!(given, ["nl", "fr"]);
}

/// Nothing that hides or turns the words around goes further than this.
#[test]
fn alerts_show_what_they_hold() {
    let json = r#"{"header":{"timestamp":1},"entity":[{"id":"a","alert":{"headerText":{"translation":[
      {"language":"fr","text":"\u202eTravaux\u0000 rue\u2066 Haute\nd\u00e8s\u001b lundi"}]}}}]}"#;
    let parsed = alerts(json.as_bytes(), &IMPORT.naming).unwrap();
    assert_eq!(parsed.items[0].header.get("fr"), "Travaux rue Haute\nd\u{e8}s lundi");
}

/// The entities are read one by one, whatever comes before or after them.
#[test]
fn a_feed_is_read_in_any_order_and_never_in_part() {
    let entity = r#"{"id":"a","vehicle":{"trip":{"tripId":"gt:tec:7-A","startDate":"20261223"},
        "position":{"latitude":50.5,"longitude":4.2}TIME}}"#;
    let list = [r#","timestamp":0"#, "", r#","timestamp":90"#, r#","timestamp":900"#]
        .map(|time| entity.replace("TIME", time))
        .join(",");
    let last = format!(r#"{{"entity":[{list}],"other":[1,{{}}],"header":{{"timestamp":"100"}}}}"#);
    let times = |json: &str| -> Vec<i64> {
        let parsed = vehicles(json.as_bytes(), &IMPORT.naming).unwrap();
        assert_eq!(parsed.feed_time, 100);
        parsed.items.iter().map(|vehicle| vehicle.time).collect()
    };
    assert_eq!(times(&last), [100, 100, 90, 160], "the header may come last");
    let first = format!(r#"{{"header":{{"timestamp":100}},"entity":[{list}]}}"#);
    assert_eq!(times(&first), [100, 100, 90, 160]);
    assert!(times(r#"{"header":{"timestamp":100}}"#).is_empty(), "a quiet night");

    for bad in [&first[..first.len() - 2], &format!("{first}x"), "[]", r#"{"entity":{}}"#, ""] {
        assert!(vehicles(bad.as_bytes(), &IMPORT.naming).is_err(), "{bad}");
    }
}

#[test]
fn too_many_entities_are_left_out() {
    let list = vec![r#"{"id":"a","alert":{}}"#; MAX_ENTITIES + 5].join(",");
    let json = format!(r#"{{"header":{{"timestamp":1}},"entity":[{list}]}}"#);
    assert_eq!(alerts(json.as_bytes(), &IMPORT.naming).unwrap().items.len(), MAX_ENTITIES);
}

#[test]
fn alerts_with_the_same_words_share_them() {
    let entity = r#"{"id":"ID","alert":{"headerText":{"translation":[{"language":"fr","text":"WORDS"}]},
        "descriptionText":{"translation":[{"language":"fr","text":"Same"}]}}}"#;
    let list = [("a", "One"), ("b", "Two"), ("c", "One")]
        .map(|(id, words)| entity.replace("ID", id).replace("WORDS", words))
        .join(",");
    let json = format!(r#"{{"header":{{"timestamp":1}},"entity":[{list}]}}"#);
    let items = alerts(json.as_bytes(), &IMPORT.naming).unwrap().items;
    let heads: Vec<&str> = items.iter().map(|alert| alert.header.get("fr")).collect();
    assert_eq!(heads, ["One", "Two", "One"]);
    assert!(std::sync::Arc::ptr_eq(&items[0].header.0, &items[2].header.0));
    assert!(std::sync::Arc::ptr_eq(&items[0].description.0, &items[1].description.0));
}

/// What is beyond a limit is read, and never built: an empty object of three bytes
/// takes a hundred in memory.
#[test]
fn nothing_is_built_beyond_the_limits() {
    let list = |one: &str, count: usize| format!("[{}5]", format!("{one},").repeat(count));
    let feed = |entities: &str| format!(r#"{{"header":{{"timestamp":1000}},"entity":{entities}}}"#);
    let entities = feed(&list("{}", MAX_ENTITIES));
    assert!(vehicles(entities.as_bytes(), &IMPORT.naming).is_ok());
    assert!(vehicles(feed(&list("{}", 3)).as_bytes(), &IMPORT.naming).is_err());
    let stops = list(r#"{"stopSequence":1}"#, MAX_STOPS);
    let trip = r#""trip":{"tripId":"gt:tec:1-A","startDate":"20261223"}"#;
    let body = feed(&format!(r#"[{{"id":"1","tripUpdate":{{{trip},"stopTimeUpdate":{stops}}}}}]"#));
    assert!(trip_updates(body.as_bytes(), &IMPORT.naming, false).is_ok());
    let informed = list(r#"{"routeId":"gr:tec:R1"}"#, MAX_INFORMED);
    let body = feed(&format!(r#"[{{"id":"1","alert":{{"informedEntity":{informed}}}}}]"#));
    assert!(alerts(body.as_bytes(), &IMPORT.naming).is_ok());
}
