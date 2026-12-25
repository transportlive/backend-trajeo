//! "Your 08:30 bus is not running": simulated days on the fixture network. Nothing is
//! sent anywhere: a false push service keeps the messages.

mod common;

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use axum::http::Method;
use bus_backend::carriers::model::{FeedSpec, Profile, RawTripUpdate, TicketInfo};
use bus_backend::carriers::tec::Tec;
use bus_backend::carriers::{Carrier, Decoder, Registry};
use bus_backend::core::clock::Clock;
use bus_backend::core::time::{Day, service_origin};
use bus_backend::modules::commute_alerts::round::{look, tick};
use bus_backend::modules::notifications::model::Letter;
use bus_backend::modules::notifications::notify;
use bus_backend::testing::{DAY, fixture, network_of};
use bus_backend::timetable::build::Import;
use common::Bench;
use serde_json::{Value, json};

const ALERTS: &str = "/v1/me/commute-alerts";

/// On the clock of a normal day.
fn at(day: Day, hour: i64, minute: i64) -> i64 {
    service_origin(day) + hour * 3_600 + minute * 60
}

#[derive(Clone, Copy)]
enum Said {
    Cancelled,
    Runs,
    Skips(u32),
}

/// What the operator says at a moment.
fn feed(bench: &mut Bench, time: i64, said: &[(&str, Day, Said)]) {
    let update = |&(trip, day, said): &(&str, Day, Said)| RawTripUpdate {
        trip_id: trip.into(),
        day,
        cancelled: matches!(said, Said::Cancelled),
        skipped: if let Said::Skips(sequence) = said { vec![sequence] } else { vec![] },
        ..RawTripUpdate::default()
    };
    bench.engine.set_updates("tec", time, said.iter().map(update).collect());
    let state = bench.engine.refresh(time);
    bench.app.publish(state);
}

/// A round at a moment, and what it would send.
async fn round(bench: &Bench, now: i64) -> Vec<Letter> {
    let (app, state) = (bench.app.clone(), bench.app.state());
    bench.app.store(move |store| look(&app, store, &state, now)).await.unwrap().0
}

fn titles(letters: &[Letter]) -> Vec<String> {
    letters.iter().map(|l| l.title.replace('\u{a0}', " ")).collect()
}

struct Rider {
    token: String,
    commute: String,
}

async fn commute(
    bench: &Bench,
    token: &str,
    (from, to): (&str, &str),
    between: [&str; 2],
) -> String {
    let body = json!({"name": "Le travail de Zoé", "fromStopId": from, "toStopId": to,
        "days": [1, 2, 3, 4, 5, 6, 7], "between": between});
    let way = bench.post_as(token, "/v1/me/commutes", body).await.expect(201);
    way["id"].as_str().unwrap().to_owned()
}

async fn switch(bench: &Bench, rider: &Rider, settings: Value) -> Value {
    let path = format!("/v1/me/commutes/{}/alert", rider.commute);
    bench.call(Method::PUT, &path, Some(&rider.token), Some(settings)).await.expect(200)
}

/// Someone who takes the bus at 08:30 from the station to the park.
async fn rider(bench: &Bench, name: &str, settings: Value) -> Rider {
    let token = bench.token(name).await;
    let commute = commute(bench, &token, ("tec:s-a", "tec:D"), ["08:15", "10:00"]).await;
    let rider = Rider { token, commute };
    switch(bench, &rider, settings).await;
    rider
}

async fn alerts(bench: &Bench, rider: &Rider) -> Vec<Value> {
    let list = bench.get_as(&rider.token, ALERTS).await.expect(200);
    list["items"].as_array().unwrap().clone()
}

/// A second bus from A to D at 08:50 on the line, and one at 09:20.
fn more_buses() -> HashMap<&'static str, String> {
    let mut files = fixture();
    let trips = files.get_mut("trips.txt").unwrap();
    trips.push_str("gr:tec:R1,week,gt:tec:5-A,one,Parc,0\ngr:tec:R1,week,gt:tec:6-A,one,Parc,0\n");
    let times = files.get_mut("stop_times.txt").unwrap();
    for (trip, hour, minute) in [("5-A", 8, 50), ("6-A", 9, 20)] {
        for (i, stop) in ["A", "B", "C", "D"].into_iter().enumerate() {
            let clock = format!("{hour:02}:{:02}:00", minute + 2 * i);
            times.push_str(&format!("{clock},{clock},0,0,gs:tec:{stop},{},gt:tec:{trip}\n", i + 1));
        }
    }
    files
}

fn bench_with(files: HashMap<&'static str, String>) -> Bench {
    let clock = Clock::Fixed(at(DAY, 8, 5));
    Bench::of(&[], clock, network_of(files).0, bus_backend::testing::carriers())
}

fn bench() -> Bench {
    bench_with(more_buses())
}

#[tokio::test]
async fn a_cancelled_bus_is_told_once_with_the_next_one() {
    let mut bench = bench();
    let anna = rider(&bench, "anna", json!({})).await;
    let gone = [("tec:2-A", DAY, Said::Cancelled)];
    // Known early: told half an hour before, not at night.
    feed(&mut bench, at(DAY, 7, 59), &gone);
    assert!(round(&bench, at(DAY, 7, 59)).await.is_empty());
    let letters = round(&bench, at(DAY, 8, 0)).await;
    assert_eq!(titles(&letters), ["Votre bus de 8 h 30 ne roule pas"]);
    let body = letters[0].body.replace('\u{a0}', " ");
    assert!(body.contains("Départ suivant : 8 h 50, bus 1, arrivée 8 h 56."), "{body}");
    assert!(body.starts_with("Démonstration"), "a replay says that it is one");
    assert!(!format!("{letters:?}").contains("Namur") && !body.contains("Zoé"), "no place");
    // Never again, whatever the number of rounds.
    for minute in 1..=35 {
        feed(&mut bench, at(DAY, 8, minute), &gone);
        assert!(round(&bench, at(DAY, 8, minute)).await.is_empty());
    }
    let found = alerts(&bench, &anna).await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["state"], "cancelled");
    assert_eq!(found[0]["reason"], "trip");
    assert_eq!(found[0]["departure"], at(DAY, 8, 30));
    assert_eq!(found[0]["from"], "Namur Gare");
    assert_eq!(found[0]["nextState"], "found");
    assert_eq!(found[0]["next"]["rides"][0]["tripId"], "tec:5-A");
    assert_eq!(found[0]["next"]["transfers"], 0);
    // Another person sees and deletes nothing.
    let ben = bench.token("ben").await;
    let path = format!("{ALERTS}/{}", found[0]["id"].as_str().unwrap());
    bench.get_as(&ben, &path).await.expect(404);
    bench.call(Method::DELETE, &path, Some(&ben), None).await.expect(404);
    bench.get_as(&anna.token, &path).await.expect(200);
    bench.call(Method::DELETE, &path, Some(&anna.token), None).await.expect(204);
    assert!(alerts(&bench, &anna).await.is_empty());
    // Deleted by its owner before the bus was due: it does not come back.
    assert!(round(&bench, at(DAY, 8, 10)).await.is_empty());
    assert!(alerts(&bench, &anna).await.is_empty());
}

#[tokio::test]
async fn a_bus_that_leaves_out_one_of_the_two_stops_is_told() {
    for (sequence, title, reason) in [
        (1, "Votre bus de 8 h 30 ne dessert pas votre arrêt", Some("boarding")),
        (4, "Votre bus de 8 h 30 ne dessert pas votre arrivée", Some("alighting")),
        (2, "", None),
    ] {
        let mut bench = bench();
        let anna = rider(&bench, "anna", json!({})).await;
        feed(&mut bench, at(DAY, 8, 5), &[("tec:2-A", DAY, Said::Skips(sequence))]);
        let letters = round(&bench, at(DAY, 8, 5)).await;
        let found = alerts(&bench, &anna).await;
        match reason {
            Some(reason) => {
                assert_eq!(titles(&letters), [title]);
                assert_eq!(found[0]["reason"], reason);
            }
            None => assert!(letters.is_empty() && found.is_empty(), "a stop on the way"),
        }
    }
}

#[tokio::test]
async fn silence_is_neither_a_cancellation_nor_its_end() {
    let mut bench = bench();
    let anna = rider(&bench, "anna", json!({})).await;
    // Never spoken of, or gone from the feed.
    feed(&mut bench, at(DAY, 8, 1), &[]);
    assert!(round(&bench, at(DAY, 8, 1)).await.is_empty());
    let gone = [("tec:2-A", DAY, Said::Cancelled)];
    // An old feed says it: nothing is told.
    feed(&mut bench, at(DAY, 8, 1), &gone);
    assert!(round(&bench, at(DAY, 8, 20)).await.is_empty());
    // Told when it speaks again; then it stops speaking of the trip: still cancelled.
    feed(&mut bench, at(DAY, 8, 21), &gone);
    assert_eq!(round(&bench, at(DAY, 8, 21)).await.len(), 1);
    feed(&mut bench, at(DAY, 8, 22), &[]);
    assert!(round(&bench, at(DAY, 8, 22)).await.is_empty());
    assert_eq!(alerts(&bench, &anna).await[0]["state"], "cancelled");
}

#[tokio::test]
async fn what_changes_is_told_once() {
    let mut bench = bench();
    let anna = rider(&bench, "anna", json!({})).await;
    let gone = ("tec:2-A", DAY, Said::Cancelled);
    feed(&mut bench, at(DAY, 8, 1), &[gone]);
    assert_eq!(round(&bench, at(DAY, 8, 1)).await.len(), 1);
    // The next one falls too.
    feed(&mut bench, at(DAY, 8, 5), &[gone, ("tec:5-A", DAY, Said::Cancelled)]);
    let letters = round(&bench, at(DAY, 8, 5)).await;
    assert_eq!(titles(&letters), ["Le départ suivant est supprimé aussi"]);
    assert!(letters[0].body.replace('\u{a0}', " ").contains("9 h 20"), "{letters:?}");
    // The bus is put back: the person who counted on the alert must know.
    feed(&mut bench, at(DAY, 8, 10), &[("tec:2-A", DAY, Said::Runs)]);
    let letters = round(&bench, at(DAY, 8, 10)).await;
    assert_eq!(titles(&letters), ["Votre bus de 8 h 30 roule finalement"]);
    let now = &alerts(&bench, &anna).await[0];
    assert_eq!((&now["state"], &now["next"]), (&json!("restored"), &Value::Null));
    feed(&mut bench, at(DAY, 8, 12), &[gone]);
    assert_eq!(titles(&round(&bench, at(DAY, 8, 12)).await), ["Votre bus de 8 h 30 ne roule pas"]);
    // And then never more, even if the feed hesitates.
    for minute in 13..30 {
        let said = if minute % 2 == 0 { Said::Cancelled } else { Said::Runs };
        feed(&mut bench, at(DAY, 8, minute), &[("tec:2-A", DAY, said)]);
        assert!(round(&bench, at(DAY, 8, minute)).await.is_empty());
    }
}

#[tokio::test]
async fn nothing_else_runs() {
    let mut files = more_buses();
    files.insert(
        "translations.txt",
        "table_name,field_name,language,translation,field_value\n\
         stops,stop_name,nl,Namen Station,Namur Gare\n"
            .to_owned(),
    );
    let mut bench = bench_with(files);
    let anna = rider(&bench, "anna", json!({"language": "nl", "showPlaces": true})).await;
    let all = ["tec:2-A", "tec:5-A", "tec:6-A"].map(|trip| (trip, DAY, Said::Cancelled));
    feed(&mut bench, at(DAY, 8, 5), &all);
    let letters = round(&bench, at(DAY, 8, 5)).await;
    assert_eq!(titles(&letters), ["Uw bus van 08:30 rijdt niet"]);
    assert!(
        letters[0].body.contains("Namen Station – Namur Parc. Geen ander vertrek"),
        "{letters:?}"
    );
    assert_eq!(alerts(&bench, &anna).await[0]["nextState"], "none");
}

#[tokio::test]
async fn an_account_that_changes_its_language_changes_its_alerts() {
    let mut bench = bench();
    let anna = rider(&bench, "anna", json!({})).await;
    let ben = rider(&bench, "ben", json!({})).await;
    let body = json!({"language": "en"});
    bench.call(Method::PATCH, "/v1/me", Some(&anna.token), Some(body)).await.expect(200);
    feed(&mut bench, at(DAY, 8, 5), &[("tec:2-A", DAY, Said::Cancelled)]);
    let mut found = titles(&round(&bench, at(DAY, 8, 5)).await);
    found.sort();
    assert_eq!(found, ["Votre bus de 8 h 30 ne roule pas", "Your 08:30 bus is not running"]);
    assert_eq!(alerts(&bench, &ben).await.len(), 1);
}

#[tokio::test]
async fn the_quiet_hours_are_quiet() {
    let mut bench = bench();
    let quiet = json!({"minutesBefore": 60, "quiet": ["22:00", "08:15"]});
    let anna = rider(&bench, "anna", quiet).await;
    let gone = [("tec:2-A", DAY, Said::Cancelled)];
    feed(&mut bench, at(DAY, 7, 40), &gone);
    assert!(round(&bench, at(DAY, 7, 40)).await.is_empty());
    assert_eq!(alerts(&bench, &anna).await.len(), 1, "it can be read in the app");
    feed(&mut bench, at(DAY, 8, 15), &gone);
    assert_eq!(round(&bench, at(DAY, 8, 15)).await.len(), 1, "told when they end");
    // Put back during the quiet hours: there is nothing to tell any more.
    let ben = rider(&bench, "ben", json!({"minutesBefore": 60, "quiet": ["22:00", "08:15"]})).await;
    feed(&mut bench, at(DAY, 7, 45), &gone);
    round(&bench, at(DAY, 7, 45)).await;
    feed(&mut bench, at(DAY, 7, 50), &[("tec:2-A", DAY, Said::Runs)]);
    round(&bench, at(DAY, 7, 50)).await;
    feed(&mut bench, at(DAY, 8, 16), &[("tec:2-A", DAY, Said::Runs)]);
    round(&bench, at(DAY, 8, 16)).await;
    assert_eq!(alerts(&bench, &ben).await[0]["state"], "restored");
}

#[tokio::test]
async fn nights_holidays_and_days_of_the_week() {
    let mut bench = bench();
    let token = bench.token("anna").await;
    // 01:00 on Thursday is a trip of Wednesday.
    let night = commute(&bench, &token, ("tec:s-a", "tec:D"), ["00:30", "02:00"]).await;
    let anna = Rider { token, commute: night };
    switch(&bench, &anna, json!({"minutesBefore": 60})).await;
    let gone = [("tec:1-N", DAY, Said::Cancelled)];
    feed(&mut bench, at(DAY, 24, 5), &gone);
    let letters = round(&bench, at(DAY, 24, 5)).await;
    assert_eq!(titles(&letters), ["Votre bus de 1 h 00 ne roule pas"]);
    // The lead goes over midnight: 00:30 is watched from 23:50 on the day before.
    let early = Rider { token: anna.token.clone(), commute: anna.commute.clone() };
    switch(&bench, &early, json!({"minutesBefore": 90})).await;
    let (day, next) = (DAY + 4, DAY + 5);
    feed(&mut bench, at(day, 23, 40), &[("tec:1-N", day, Said::Cancelled)]);
    assert_eq!(round(&bench, at(day, 23, 40)).await.len(), 1);
    assert_eq!(bus_backend::core::time::local_day(at(day, 25, 0)), next);

    // The 25th has no bus in the timetable: nothing to watch, nothing to say.
    let ben = rider(&bench, "ben", json!({})).await;
    let holiday = DAY + 2;
    feed(&mut bench, at(holiday, 8, 5), &[("tec:2-A", holiday, Said::Cancelled)]);
    assert!(round(&bench, at(holiday, 8, 5)).await.is_empty());
    // Sunday the 27th runs as a weekday. The person does not travel on Sundays.
    let sunday = DAY + 4;
    let days = json!({"days": [1, 2, 3, 4, 5]});
    let path = format!("/v1/me/commutes/{}", ben.commute);
    bench.call(Method::PATCH, &path, Some(&ben.token), Some(days)).await.expect(200);
    feed(&mut bench, at(sunday, 8, 5), &[("tec:2-A", sunday, Said::Cancelled)]);
    assert!(round(&bench, at(sunday, 8, 5)).await.is_empty());
    let days = json!({"days": [7]});
    bench.call(Method::PATCH, &path, Some(&ben.token), Some(days)).await.expect(200);
    assert_eq!(round(&bench, at(sunday, 8, 5)).await.len(), 1);
}

#[tokio::test]
async fn the_clocks_change() {
    let mut files = more_buses();
    for text in files.values_mut() {
        *text = text.replace("20270105", "20270430").replace("20270320,1,1,0", "20270430,1,1,1");
        *text = text.replace("20261220,0,1,1,1", "20261220,1,1,1,1");
    }
    let clock = Clock::Fixed(at(DAY, 8, 5));
    let network = network_of(files).0;
    let mut bench = Bench::of(&[], clock, network, bus_backend::testing::carriers());
    rider(&bench, "anna", json!({})).await;
    // Sunday 28 March 2027, one hour shorter: 08:05 is seven hours after midnight.
    let spring = 20_905;
    let now = at(spring, 8, 5);
    let clock = bus_backend::core::time::local_minutes(now);
    assert_eq!((bus_backend::core::time::format_day(spring).as_str(), clock), ("2027-03-28", 485));
    feed(&mut bench, now, &[("tec:2-A", spring, Said::Cancelled)]);
    assert_eq!(titles(&round(&bench, now).await), ["Votre bus de 8 h 30 ne roule pas"]);
}

#[tokio::test]
async fn two_commutes_with_the_same_bus_make_one_message() {
    let mut bench = bench();
    let anna = rider(&bench, "anna", json!({})).await;
    let second = commute(&bench, &anna.token, ("tec:B", "tec:s-c"), ["08:00", "09:00"]).await;
    let other = Rider { token: anna.token.clone(), commute: second };
    switch(&bench, &other, json!({"departure": "08:25"})).await;
    // And she follows the line.
    let notify = json!({"notify": {"alerts": true, "delayMinutes": null}});
    let path = "/v1/me/favorites/route/tec:R1";
    bench.call(Method::PUT, path, Some(&anna.token), Some(notify)).await.expect(200);
    let phone = json!({"pushToken": "ExponentPushToken[abcdefghijklmnop]", "platform": "ios"});
    bench.post_as(&anna.token, "/v1/me/devices", phone).await.expect(204);
    feed(&mut bench, at(DAY, 8, 5), &[("tec:2-A", DAY, Said::Cancelled)]);

    // The push service is down: told in the next round.
    bench.outbox.1.store(true, Ordering::Relaxed);
    tick(&bench.app).await.unwrap();
    assert!(bench.outbox.0.lock().unwrap().is_empty());
    bench.outbox.1.store(false, Ordering::Relaxed);
    for _ in 0..3 {
        tick(&bench.app).await.unwrap();
        notify::tick(&bench.app).await.unwrap();
    }
    let sent = bench.outbox.0.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].data["type"], "commute");
    let id = sent[0].data["alertId"].as_str().unwrap();
    let found = alerts(&bench, &anna).await;
    assert!(found.iter().any(|a| a["id"] == id));
    assert!(sent[0].ttl <= 45 * 60 && sent[0].ttl >= 25 * 60, "{}", sent[0].ttl);
}

#[tokio::test]
async fn the_switch_says_what_it_can_do() {
    let mut bench = bench();
    feed(&mut bench, at(DAY, 8, 5), &[]);
    let anna = rider(&bench, "anna", json!({})).await;
    // It is 08:05 for the server.
    feed(&mut bench, at(DAY, 7, 50), &[]);
    let list = bench.get_as(&anna.token, ALERTS).await.expect(200);
    assert_eq!(list["rules"][0]["watch"], "silent");
    feed(&mut bench, at(DAY, 8, 5), &[]);
    let list = bench.get_as(&anna.token, ALERTS).await.expect(200);
    let rule = &list["rules"][0];
    assert_eq!(rule["watch"], "on");
    assert_eq!(rule["minutesBefore"], 30);
    assert_eq!((&rule["quiet"], &rule["showPlaces"]), (&Value::Null, &json!(false)));
    assert_eq!((&rule["departure"], &rule["next"]["line"]), (&json!("08:15"), &json!("1")));
    assert_eq!(rule["next"]["departure"], at(DAY, 8, 30));
    for (bad, why) in [
        (json!({"minutesBefore": 5}), "too short"),
        (json!({"minutesBefore": 121}), "too long"),
        (json!({"departure": "07:00"}), "outside of the commute"),
        (json!({"departure": "25:00"}), "not a time"),
        (json!({"quiet": ["08:00", "08:00"]}), "empty"),
        (json!({"language": "de"}), "unknown"),
    ] {
        let path = format!("/v1/me/commutes/{}/alert", anna.commute);
        let answer = bench.call(Method::PUT, &path, Some(&anna.token), Some(bad)).await;
        assert_eq!(answer.code(), "bad_request", "{why}");
        let ben = bench.token(&format!("ben{}", why.len())).await;
        let answer = bench.call(Method::PUT, &path, Some(&ben), Some(json!({}))).await;
        assert_eq!(answer.code(), "not_found");
    }
    // With a change, no single bus goes there.
    let far = commute(&bench, &anna.token, ("tec:s-a", "tec:F"), ["08:00", "09:00"]).await;
    let far = Rider { token: anna.token.clone(), commute: far };
    let rule = switch(&bench, &far, json!({})).await;
    assert_eq!((&rule["watch"], &rule["next"]), (&json!("noDirect"), &Value::Null));
    // Off, and everything about it is gone.
    feed(&mut bench, at(DAY, 8, 5), &[("tec:2-A", DAY, Said::Cancelled)]);
    round(&bench, at(DAY, 8, 5)).await;
    assert_eq!(alerts(&bench, &anna).await.len(), 1);
    let export = bench.get_as(&anna.token, "/v1/me/export").await.expect(200);
    assert_eq!(export["commuteRules"].as_array().unwrap().len(), 2);
    assert_eq!(export["commuteAlerts"][0]["from"], "Namur Gare");
    let path = format!("/v1/me/commutes/{}/alert", anna.commute);
    bench.call(Method::DELETE, &path, Some(&anna.token), None).await.expect(204);
    bench.call(Method::DELETE, &path, Some(&anna.token), None).await.expect(404);
    assert!(alerts(&bench, &anna).await.is_empty());
}

#[tokio::test]
async fn nothing_stays_after_the_account_nor_after_two_days() {
    let mut bench = bench();
    let count = |bench: &Bench, table: &str| -> i64 {
        let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
        db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    };
    let anna = rider(&bench, "anna", json!({})).await;
    rider(&bench, "ben", json!({})).await;
    feed(&mut bench, at(DAY, 8, 5), &[("tec:2-A", DAY, Said::Cancelled)]);
    assert_eq!(round(&bench, at(DAY, 8, 5)).await.len(), 2);
    let body = json!({"currentPassword": common::passphrase("anna")});
    bench.call(Method::DELETE, "/v1/me", Some(&anna.token), Some(body)).await.expect(204);
    assert_eq!((count(&bench, "commute_rules"), count(&bench, "commute_news")), (1, 1));
    bench.sql("UPDATE commute_news SET created_at = created_at - 172800", []);
    bus_backend::jobs::maintain(&bench.app).await.unwrap();
    assert_eq!((count(&bench, "commute_rules"), count(&bench, "commute_news")), (1, 0));
}

/// The same buses, of a carrier that never says which trips are cancelled.
struct Mute;

impl Carrier for Mute {
    fn profile(&self) -> &'static Profile {
        &bus_backend::carriers::tec::model::PROFILE
    }

    fn import(&self) -> Import {
        Tec.import()
    }

    fn feeds(&self) -> &'static [FeedSpec] {
        &[]
    }

    fn decoder(&self) -> Box<dyn Decoder> {
        Tec.decoder()
    }

    fn tickets(&self) -> TicketInfo {
        Tec.tickets()
    }
}

#[tokio::test]
async fn a_carrier_that_does_not_say_it_promises_nothing() {
    let clock = Clock::Fixed(at(DAY, 8, 5));
    let network = network_of(more_buses()).0;
    let bench = Bench::of(&[], clock, network, Registry::of(vec![&Mute]));
    let anna = rider(&bench, "anna", json!({})).await;
    let list = bench.get_as(&anna.token, ALERTS).await.expect(200);
    assert_eq!(list["rules"][0]["watch"], "notPublished");
    assert_eq!(list["rules"][0]["next"]["carrierId"], "tec");
    assert!(round(&bench, at(DAY, 8, 5)).await.is_empty());
}
