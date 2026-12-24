use std::sync::atomic::AtomicBool;

use serde_json::Value;

use super::super::cell::Cell;
use super::super::model::{Caveat, DayFilter, Order, Period, Scope};
use super::super::report::{Figures, Subject, caveats};
use super::super::service::{Question, compute};
use super::*;
use crate::core::figures::count;

fn ask(stats: &NetworkStatistics, question: &Question) -> Value {
    let body = compute(stats, question, false, &AtomicBool::new(false)).unwrap();
    serde_json::from_slice(&body).unwrap()
}

fn report(subject: Subject, text: &str, years: u8) -> Question {
    let period = Period::parse(text).unwrap();
    Question::Report { subject, scope: Scope::default(), period, years }
}

fn ids(list: &Value) -> Vec<&str> {
    let list = list.as_array().unwrap();
    list.iter().map(|item| item["period"]["id"].as_str().unwrap()).collect()
}

#[test]
fn the_first_day_is_honest() {
    let dir = tempfile::tempdir().unwrap();
    let now = local_time_on(day("2027-03-05"), 14);
    let stats = open(dir.path(), now);
    stats.count(now, now, "red", &[trip("red:1", Some(30)), trip("red:1", None)]);
    stats.flush(now).unwrap();
    assert!(stats.is_collecting(now) && stats.catalog().range().is_none());
    for text in ["2027-03-05", "2027-W09", "2027-03", "2027"] {
        let answer = ask(&stats, &report(Subject::Network, text, 5));
        assert!(answer["figures"].is_null() && answer["previous"].is_null());
        assert_eq!(answer["years"], serde_json::json!([]));
        assert!(answer["parts"].as_array().unwrap().iter().all(|p| p["figures"].is_null()));
        assert_eq!(answer["period"]["complete"], false);
    }
    let period = Period::parse("2027-03").unwrap();
    let question =
        Question::Ranking { scope: Scope::default(), period, order: Order::Late, limit: 10 };
    assert_eq!(ask(&stats, &question)["items"], serde_json::json!([]));
}

#[test]
fn periods_in_progress_are_compared_with_the_same_part() {
    let dir = tempfile::tempdir().unwrap();
    // Two pieces of history, in March 2027 and March 2028.
    let mut list = events(1, day("2027-02-20"), day("2027-03-31"));
    list.extend(events(2, day("2028-03-01"), day("2028-03-10")));
    let stats = fill(dir.path(), &list);
    let answer = ask(&stats, &report(Subject::Network, "2028-03", 5));
    assert_eq!(answer["period"]["until"], "2028-03-10");
    assert_eq!(answer["period"]["complete"], false);
    assert_eq!(ids(&answer["years"]), ["2028-03", "2027-03"]);
    let before = &answer["years"][1];
    assert_eq!(
        (&before["period"]["until"], &before["figures"]["observedDays"]),
        (&Value::from("2027-03-10"), &Value::from(10))
    );
    assert_eq!(answer["previous"]["period"]["id"], "2028-02");
    assert!(answer["previous"]["figures"].is_null(), "said, and not invented");
    assert_eq!(answer["navigation"]["previous"], "2028-02");
    assert!(answer["navigation"]["next"].is_null());
    assert_eq!(answer["navigation"]["units"]["week"], "2028-W10");

    let answer = ask(&stats, &report(Subject::Network, "2027-03", 5));
    assert_eq!(answer["period"]["complete"], true);
    assert_eq!(answer["previous"]["period"]["id"], "2027-02");
    let known: Vec<&str> = answer["previous"]["caveats"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(known.contains(&"coverage"), "nine days against a month: {known:?}");
    assert_eq!(answer["parts"].as_array().unwrap().len(), 31);
    // The chosen year stays in a short list.
    let answer = ask(&stats, &report(Subject::Network, "2027-03", 1));
    assert_eq!(ids(&answer["years"]), ["2027-03"]);
    let week = ask(&stats, &report(Subject::Network, "2028-W10", 5));
    assert_eq!(ids(&week["years"]), ["2028-W10", "2027-W10"]);
}

#[test]
fn published_figures_are_rounded() {
    assert_eq!(
        [0, 4, 5, 7, 8, 12, 13].map(count),
        [None, None, Some(5), Some(5), Some(10), Some(10), Some(15)]
    );
    let dir = tempfile::tempdir().unwrap();
    let noon = local_time_on(day("2027-05-04"), 12);
    let stats = open(dir.path(), noon);
    let mut trips = vec![trip("red:1", Some(30)); 11];
    trips.extend(vec![trip("red:1", Some(400)); 2]);
    trips.push(trip("red:1", None));
    // Not half way: not counted.
    trips.push(Measure { main: false, ..trip("red:1", Some(0)) });
    trips.push(trip("red:unknown", Some(0)));
    stats.count(noon, noon, "red", &trips);
    stats.flush(noon + 86_400).unwrap();
    let answer = ask(&stats, &report(Subject::Line(0), "2027-05-04", 5));
    let figures = &answer["figures"];
    assert_eq!(
        (figures["trips"].as_u64(), figures["onTimeShare"].as_f64()),
        (Some(15), Some(0.85))
    );
    assert!(figures["cancelled"].is_null() && figures["cancelledShare"].is_null());
    assert_eq!(
        (figures["medianDelay"].as_i64(), figures["p90Delay"].as_i64()),
        (Some(45), Some(390))
    );
    assert_eq!(answer["line"]["routeId"], "red:1");
    assert!(answer["hours"].is_null(), "kept by whole month only");
}

#[test]
fn lines_are_ranked_on_a_large_enough_sample() {
    let dir = tempfile::tempdir().unwrap();
    let events = events(31, day("2027-01-25"), day("2027-03-02"));
    let stats = fill(dir.path(), &events);
    let ask_for = |text: &str, order, scope| {
        let period = Period::parse(text).unwrap();
        ask(&stats, &Question::Ranking { scope, period, order, limit: 2 })
    };
    let answer = ask_for("2027-02", Order::Late, Scope::default());
    assert_eq!((&answer["ranked"], &answer["tooSmall"]), (&Value::from(3), &Value::from(1)));
    assert_eq!(answer["items"].as_array().unwrap().len(), 2);
    let share = |answer: &Value, at: usize| answer["items"][at]["onTimeShare"].as_f64().unwrap();
    assert!(share(&answer, 0) <= share(&answer, 1));
    let best = ask_for("2027-02", Order::Punctual, Scope::default());
    assert!(share(&best, 0) >= share(&answer, 0));
    let week = ask_for("2027-W06", Order::Late, Scope::default());
    assert_eq!(week["ranked"], 3);
    let red =
        Scope { carrier: Some("red".into()), kind: Some("tram".into()), days: DayFilter::All };
    let red = ask_for("2027-02", Order::Cancelled, red);
    assert_eq!(
        (&red["ranked"], &red["items"][0]["routeId"]),
        (&Value::from(1), &Value::from("red:2"))
    );
}

#[test]
fn unlike_periods_are_flagged() {
    let mut cell = Cell::default();
    cell.add(Some(10), 100);
    let month = Figures {
        cell,
        coverage: 0.98,
        days: 31,
        working_days: 23,
        carriers: vec!["blue".into(), "red".into()],
    };
    assert_eq!(caveats(&month, &month), []);
    let other = |change: fn(&mut Figures)| {
        let mut other = month.clone();
        change(&mut other);
        caveats(&month, &other)
    };
    assert_eq!(other(|f| f.working_days = 22), [], "months differ by a day or two");
    assert_eq!(other(|f| f.coverage = 0.7), [Caveat::Coverage]);
    assert_eq!(other(|f| f.working_days = 17), [Caveat::Days]);
    assert_eq!(other(|f| f.carriers.truncate(1)), [Caveat::Carriers]);
    assert_eq!(other(|f| f.cell = Cell::default()), [Caveat::Sample]);
    let mut half = month.clone();
    half.coverage = 0.4;
    assert_eq!(caveats(&half, &half), [Caveat::Coverage], "alike, and both too thin");
}

#[test]
fn periods_without_data_are_empty() {
    let dir = tempfile::tempdir().unwrap();
    let stats = fill(dir.path(), &events(1, day("2027-01-30"), day("2027-02-02")));
    for text in ["2027-02-03", "2027-W06", "2027-03", "2029", "2026", "2026-12-31", "2021-01-01"] {
        let answer = ask(&stats, &report(Subject::Network, text, 5));
        assert!(answer["figures"].is_null(), "{text}");
        ask(&stats, &report(Subject::Line(0), text, 5));
        let period = Period::parse(text).unwrap();
        let scope = Scope::default();
        ask(&stats, &Question::Ranking { scope, period, order: Order::Late, limit: 9 });
    }
}

#[test]
fn an_abandoned_question_stops() {
    let dir = tempfile::tempdir().unwrap();
    let stats = fill(dir.path(), &events(1, day("2027-01-30"), day("2027-02-02")));
    let stopped = AtomicBool::new(true);
    assert!(compute(&stats, &report(Subject::Network, "2027", 5), false, &stopped).is_err());
}

/// Five hundred orders and lengths are not five hundred readings of the disk.
#[test]
fn the_sums_are_read_once_for_all_the_rankings() {
    let dir = tempfile::tempdir().unwrap();
    let stats = fill(dir.path(), &events(1, day("2027-02-20"), day("2027-04-10")));
    let ranking = |text: &str, order, limit| Question::Ranking {
        scope: Scope::default(),
        period: Period::parse(text).unwrap(),
        order,
        limit,
    };
    let count = |question| ask(&stats, &question)["items"].as_array().unwrap().len();
    let first = count(ranking("2027-03", Order::Late, 50));
    assert!(first > 1);
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }
            .unwrap();
    }
    assert_eq!(count(ranking("2027-03", Order::Punctual, 50)), first);
    assert_eq!(count(ranking("2027-03", Order::Cancelled, 1)), 1);
    let other = compute(&stats, &ranking("2027-02", Order::Late, 5), false, &AtomicBool::default());
    let read = other.map(|body| String::from_utf8_lossy(&body).contains("\"items\":[]"));
    assert!(read.unwrap_or(true), "the disk was really needed");
}
