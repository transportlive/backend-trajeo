//! The parts of the module, one by one. What they do together is in
//! `tests/traffic.rs`.

use super::judge::judge;
use super::model::{HOURS, Pass, Reference, State, kind_of_hour};
use super::references::{Learnt, References};
use super::repository::File;
use super::sections::Section;
use crate::core::geo::Point5;
use crate::core::time::local_time_on;
use crate::testing::DAY;

const NOW: i64 = 1_800_000_000;
/// Seconds for one metre: 36 km/h.
const NORMAL: f32 = 0.1;

/// Passages on section 0 of as many trips, the first one just now, each a minute
/// after the next. A figure is how many times slower than planned a trip was.
fn passes(ratios: &[f32]) -> Vec<Pass> {
    let pass = |(index, ratio): (usize, &f32)| Pass {
        section: 0,
        trip: index as u32,
        time: NOW - index as i64 * 60,
        pace: NORMAL * ratio,
        planned: NORMAL / super::judge::PLAN_FACTOR,
    };
    ratios.iter().enumerate().map(pass).collect()
}

fn state(recent: &[Pass], waiting: &[Pass]) -> Option<State> {
    let verdicts = judge(recent.iter().copied(), waiting, &References::default(), 0, NOW);
    verdicts.first().map(|v| v.state)
}

#[test]
fn three_trips_must_agree() {
    assert_eq!(state(&passes(&[1.0, 1.0]), &[]), None);
    assert_eq!(state(&passes(&[1.0, 1.1, 0.9]), &[]), Some(State::Free));
    assert_eq!(state(&passes(&[2.0, 1.8, 1.9]), &[]), Some(State::Slow));
    assert_eq!(state(&passes(&[4.0, 3.0, 5.0]), &[]), Some(State::Jammed));
    // Two of each: nobody knows.
    assert_eq!(state(&passes(&[2.0, 2.0, 1.0, 1.0]), &[]), None);
    // One is stuck, or has a break.
    assert_eq!(state(&passes(&[9.0, 1.0, 1.0, 1.0]), &[]), Some(State::Free));
    assert_eq!(state(&passes(&[9.0, 1.0, 1.0]), &[]), None);
}

#[test]
fn the_same_trip_counts_once_and_old_ones_not_at_all() {
    let mut same = passes(&[3.0, 3.0, 3.0, 3.0]);
    same.iter_mut().for_each(|p| p.trip %= 2);
    assert_eq!(state(&same, &[]), None);
    let mut old = passes(&[3.0, 3.0, 3.0]);
    old[2].time = NOW - 1_201;
    assert_eq!(state(&old, &[]), None);
    // The last ones decide.
    assert_eq!(state(&passes(&[1.0, 1.0, 1.0, 1.0, 4.0, 4.0, 4.0]), &[]), Some(State::Free));
}

#[test]
fn a_bus_on_its_way_tells_a_queue_but_never_a_free_road() {
    let mut waiting = passes(&[3.0, 3.0, 3.0]);
    waiting.iter_mut().for_each(|p| p.trip += 100);
    assert_eq!(state(&[], &waiting), Some(State::Jammed));
    waiting.iter_mut().for_each(|p| p.pace = NORMAL);
    assert_eq!(state(&[], &waiting), None);
}

fn section(lat: i32, heading: u16) -> Section {
    Section { middle: Point5 { lat, lon: 450_000 }, heading, length: 300, from: 0, to: 0 }
}

fn learn(references: &mut References, days: i32, trips: usize, pace: f32) {
    for day in 0..days {
        for _ in 0..trips {
            references.learn(&Pass { pace, ..passes(&[1.0])[0] }, 0, DAY + day);
        }
    }
}

fn learner() -> (Vec<Section>, References) {
    let sections = vec![section(5_000_000, 90)];
    let references = References::import(&sections, &[]);
    (sections, references)
}

#[test]
fn the_usual_speed_needs_several_days_then_replaces_the_timetable() {
    let (_, mut references) = learner();
    learn(&mut references, 2, 30, 0.2);
    assert_eq!(references.usual(0, 0), None, "two days are not a habit");
    learn(&mut references, 3, 30, 0.2);
    let usual = references.usual(0, 0).unwrap();
    assert!((usual / 0.2 - 1.0).abs() < 0.13, "{usual}");
    assert_eq!(references.usual(0, 1), None, "another hour is another habit");
    // Twice slower than planned, as every day.
    let verdicts = judge(passes(&[2.0, 2.0, 2.0]).into_iter(), &[], &references, 0, NOW);
    assert_eq!((verdicts[0].state, verdicts[0].reference), (State::Free, Reference::Usual));
}

#[test]
fn the_usual_speed_follows_the_road_slowly() {
    let (_, mut references) = learner();
    learn(&mut references, 10, 20, 0.1);
    learn(&mut references, 1, 20, 0.4);
    assert!(references.usual(0, 0).unwrap() < 0.13, "one bad day changes nothing");
    learn(&mut references, 20, 20, 0.4);
    assert!(references.usual(0, 0).unwrap() > 0.35, "a street rebuilt does");
}

#[test]
fn what_was_learnt_survives_a_new_timetable() {
    let (sections, mut references) = learner();
    learn(&mut references, 4, 20, 0.2);
    let known = references.export(&sections);
    // The same street 20 m away, the other direction, and another street.
    let list = [section(5_000_300, 90), section(5_000_000, 270), section(5_000_018, 100)];
    let moved = References::import(&list, &known);
    assert_eq!((moved.usual(0, 0), moved.usual(1, 0)), (None, None));
    assert_eq!(moved.usual(2, 0), references.usual(0, 0));
}

fn known(count: i32) -> Vec<Learnt> {
    let (sections, mut references) = learner();
    learn(&mut references, 3, 20, 0.2);
    let one = references.export(&sections)[0];
    let place = |i: i32| Learnt { middle: Point5 { lat: 5_000_000 + i, lon: -i }, ..one };
    (0..count).map(place).collect()
}

#[test]
fn the_file_is_whole_or_put_aside() {
    let dir = tempfile::tempdir().unwrap();
    let file = File::new(&dir.path().join("traffic"));
    assert!(file.load().unwrap().is_empty());
    let all = known(500);
    file.save(&all).unwrap();
    assert_eq!(file.load().unwrap(), all);

    let path = dir.path().join("traffic/references.bin");
    let good = std::fs::read(&path).unwrap();
    // A crash in the middle of a write leaves another file, which is ignored.
    std::fs::write(path.with_extension("tmp"), &good[..20]).unwrap();
    assert_eq!(file.load().unwrap(), all);
    for (at, change) in [(0, 1u8), (30, 0x40), (good.len() - 1, 1)] {
        let mut bad = good.clone();
        bad[at] ^= change;
        std::fs::write(&path, &bad).unwrap();
        assert!(file.load().unwrap().is_empty(), "byte {at}");
        assert!(!path.exists() && path.with_extension("damaged").exists());
    }
    std::fs::write(&path, &good[..good.len() / 2]).unwrap();
    assert!(file.load().unwrap().is_empty());
    file.save(&all).unwrap();
    assert_eq!(file.load().unwrap(), all);
}

#[test]
fn hours_of_the_same_kind_are_together() {
    // DAY is a Wednesday.
    let kind = |day, hour| kind_of_hour(local_time_on(DAY + day, hour));
    assert_eq!([kind(0, 7), kind(0, 12), kind(0, 17), kind(0, 21), kind(0, 3)], [0, 1, 2, 3, 3]);
    assert_eq!([kind(3, 12), kind(4, 12), kind(3, 7)], [4, 4, 5]);
    assert!((0..7).all(|day| (0..24).all(|hour| kind(day, hour) < HOURS)));
}
