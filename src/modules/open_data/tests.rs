use super::*;
use std::fs;

use super::model::{Punctuality, PunctualityKey};
use crate::carriers::model::{Observation, RawTripUpdate};
use crate::core::time::service_origin;
use crate::testing::{DAY, line_timetable};

fn update(until: u32) -> Vec<RawTripUpdate> {
    let time = service_origin(DAY) + 8 * 3600;
    vec![RawTripUpdate {
        trip_id: "tec:1-A".into(),
        day: DAY,
        cancelled: false,
        observations: (1..=until)
            .map(|sequence| Observation { sequence, delay: 60 * sequence as i32, time })
            .collect(),
        skipped: vec![],
        ..RawTripUpdate::default()
    }]
}

fn passages(book: &PunctualityBook) -> i64 {
    book.0.lock().unwrap().pending.values().map(|p| p.passages).sum()
}

#[test]
fn each_passage_is_counted_once() {
    let t = line_timetable();
    let book = PunctualityBook::default();
    let now = service_origin(DAY) + 9 * 3600;
    book.observe("tec", &t, &update(1), now);
    assert_eq!(passages(&book), 0, "may have been counted before the restart");
    book.observe("tec", &t, &update(3), now);
    book.observe("tec", &t, &update(3), now);
    assert_eq!(passages(&book), 2);
    let inner = book.0.lock().unwrap();
    let on_time: i64 = inner.pending.values().map(|p| p.on_time).sum();
    assert_eq!(on_time, 1, "2 min late is on time, 3 min is not");
    assert!(inner.pending.keys().all(|k| k.hour == 8 && k.month == "2026-12"));
}

#[test]
fn statistics_get_each_passage_and_one_main_measure_per_trip() {
    let t = line_timetable();
    let book = PunctualityBook::default();
    let at = |minutes: i64| service_origin(DAY) + 8 * 3_600 + minutes * 60;
    let mut updates = update(1);
    // 2-A runs from 08:30 to 08:36, and is cancelled.
    updates.push(RawTripUpdate {
        trip_id: "tec:2-A".into(),
        day: DAY,
        cancelled: true,
        observations: vec![],
        skipped: vec![],
        ..RawTripUpdate::default()
    });
    assert!(book.observe("tec", &t, &updates, at(29)).is_empty());
    let mut seen = Vec::new();
    for (until, minute) in [(2, 30), (4, 33), (4, 35), (4, 50)] {
        updates[0] = update(until).remove(0);
        seen.extend(book.observe("tec", &t, &updates, at(minute)));
    }
    let list = |cancelled: bool| -> Vec<(&str, u16, bool)> {
        let kept = seen.iter().filter(|m| m.delay.is_none() == cancelled);
        kept.map(|m| (m.stop.as_str(), m.minute, m.main)).collect()
    };
    assert_eq!(list(false), [("tec:B", 482, false), ("tec:C", 484, true), ("tec:D", 486, false)]);
    let gone =
        [("tec:A", 510, false), ("tec:B", 512, false), ("tec:C", 514, true), ("tec:D", 516, false)];
    assert_eq!(list(true), gone);
    assert!(seen.iter().all(|m| m.route == "tec:R1"));
}

#[test]
fn future_times_are_predictions_not_measures() {
    let book = PunctualityBook::default();
    book.observe("tec", &line_timetable(), &[], service_origin(DAY));
    book.observe("tec", &line_timetable(), &update(3), service_origin(DAY));
    assert_eq!(passages(&book), 0);
}

#[test]
fn a_month_is_published_once_and_only_when_finished() {
    let dir = tempfile::tempdir().unwrap();
    let db = tempfile::tempdir().unwrap();
    let store = crate::core::database::Database::open(&db.path().join("t.db")).unwrap();
    let add = || {
        let key = PunctualityKey {
            month: "2026-01".into(),
            route_id: "tec:R1".into(),
            stop_id: "tec:B".into(),
            hour: 8,
        };
        let value = Punctuality { passages: 9, delay_sum: 90, on_time: 9 };
        store.add_punctuality(&[(key, value)]).unwrap();
    };
    let day = |text| crate::core::time::parse_iso_date(text).unwrap();
    let path = dir.path().join("punctuality-2026-01.csv.gz");
    add();
    // A file of the month in progress, from an older version, goes away.
    fs::write(&path, "partial").unwrap();
    export(&store, dir.path(), day("2026-01-31")).unwrap();
    assert!(!path.exists());
    export(&store, dir.path(), day("2026-02-01")).unwrap();
    assert!(!path.exists(), "the last night may still arrive");
    export(&store, dir.path(), day("2026-02-02")).unwrap();
    let first = read(&path);
    assert!(first.ends_with("2026-01,tec:R1,tec:B,8,10,10,1.000\n"), "{first}");
    assert!(store.punctuality_months().unwrap().is_empty(), "the file is enough");
    add();
    export(&store, dir.path(), day("2026-02-03")).unwrap();
    assert_eq!(read(&path), first, "no second version");
    assert!(store.punctuality_months().unwrap().is_empty());
    let listed = datasets(dir.path(), "source");
    assert_eq!(listed[0].title, "Ponctualité par ligne, arrêt et heure, janvier 2026");
    assert_eq!(listed[0].kind, "punctuality");
}

fn read(path: &std::path::Path) -> String {
    std::io::read_to_string(flate2::read::GzDecoder::new(fs::File::open(path).unwrap())).unwrap()
}

/// The date comes from the operator: it must not open a month of its own.
#[test]
fn only_the_days_around_today_are_counted() {
    let (t, book) = (line_timetable(), PunctualityBook::default());
    let now = service_origin(DAY) + 9 * 3_600;
    book.observe("tec", &t, &[], now);
    for day in [DAY - 400, DAY - 2, DAY + 2, 0] {
        let mut updates = update(3);
        updates[0].day = day;
        assert!(book.observe("tec", &t, &updates, now).is_empty(), "{day}");
    }
    assert_eq!(passages(&book), 0);
    book.observe("tec", &t, &update(3), now);
    assert_eq!(passages(&book), 3);
}

#[test]
fn a_month_that_cannot_be_written_keeps_its_counters() {
    let dir = tempfile::tempdir().unwrap();
    let store = crate::core::database::Database::open(&dir.path().join("t.db")).unwrap();
    let key = PunctualityKey {
        month: "2026-01".into(),
        route_id: "tec:R1".into(),
        stop_id: "tec:B".into(),
        hour: 8,
    };
    store
        .add_punctuality(&[(key, Punctuality { passages: 9, delay_sum: 90, on_time: 9 })])
        .unwrap();
    let open = dir.path().join("open");
    // In the way of the temporary file.
    fs::create_dir_all(open.join("punctuality-2026-01.csv.tmp")).unwrap();
    let day = crate::core::time::parse_iso_date("2026-02-02").unwrap();
    assert!(export(&store, &open, day).is_err());
    assert_eq!(store.punctuality_months().unwrap(), ["2026-01"]);
}

#[test]
fn dataset_names_cannot_leave_the_directory() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("punctuality-2026-12.csv.gz"), "x").unwrap();
    assert!(dataset_path(dir.path(), "punctuality-2026-12").is_some());
    for bad in ["../punctuality-2026-12", "punctuality-../../x", "punctuality-2026-11", "users"] {
        assert!(dataset_path(dir.path(), bad).is_none(), "{bad}");
    }
}
