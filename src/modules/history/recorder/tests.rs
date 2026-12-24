use std::sync::Arc;

use super::*;
use crate::carriers::model::RawVehicle;
use crate::carriers::selection::Selection;
use crate::core::geo::Point5;
use crate::modules::vehicles::engine::Engine;
use crate::testing::{DAY, carriers, line_timetable};

/// A block boundary, so that tests cross it at will.
const T: i64 = 1_798_052_400;

fn vehicle(trip: &str, lon: f64, time: i64) -> RawVehicle {
    RawVehicle {
        trip_id: trip.into(),
        route_id: "tec:R1".into(),
        day: DAY,
        point: Point5::from_degrees(50.0, lon),
        bearing: Some(90),
        speed_kmh: Some(44),
        sequence: None,
        stopped: false,
        time,
        ..RawVehicle::default()
    }
}

fn record(history: &History, engine: &mut Engine, time: i64) {
    let vehicles = vec![vehicle("tec:1-A", 4.01, time), vehicle("tec:3-A", 4.02, time)];
    engine.set_vehicles("tec", time, vehicles);
    history.record(&engine.refresh(time)).unwrap();
}

fn query(from: i64, to: i64) -> RangeQuery {
    RangeQuery {
        from,
        to,
        step: 1,
        bbox: None,
        circle: None,
        routes: vec![],
        selection: Selection::default(),
    }
}

fn frames(mut bytes: Bytes) -> Vec<Bytes> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let length = u32::from_le_bytes(bytes.split_to(4)[..].try_into().unwrap());
        out.push(bytes.split_to(length as usize));
    }
    out
}

fn handles(frame: &Bytes) -> Vec<[u8; 4]> {
    let mut handles: Vec<[u8; 4]> =
        frame[12..].chunks(24).map(|r| r[..4].try_into().unwrap()).collect();
    handles.sort_unstable();
    handles
}

#[test]
fn range_across_a_block_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let history = History::open(dir.path(), i64::MAX).unwrap();
    let t = Arc::new(line_timetable());
    let mut engine = Engine::new(t.clone(), Arc::default(), &carriers());
    for time in [T - 60, T - 30, T, T + 30] {
        record(&history, &mut engine, time);
    }
    record(&history, &mut engine, T + 45); // Same step again: ignored.
    assert_eq!(history.range(), Some((T - 60, T + 30)));

    let first = frames(history.query(&t, &query(T - 60, T + 60)).unwrap());
    assert_eq!(first.len(), 4);
    // Same vehicle, same handle within an answer, on both sides.
    assert_eq!(handles(&first[0]), handles(&first[3]));
    // Speed is never served, and handles change from one answer to the next.
    assert!(first[0][12..].chunks(24).all(|r| r[21] == 255));
    let second = frames(history.query(&t, &query(T - 60, T + 60)).unwrap());
    assert_ne!(handles(&first[0]), handles(&second[0]));
    let live = engine.state().vehicles[0].handle.to_le_bytes();
    assert!(!handles(&first[0]).contains(&live));

    let one = RangeQuery { routes: vec!["tec:R2".into()], ..query(T, T) };
    assert_eq!(frames(history.query(&t, &one).unwrap())[0][2], 1);
    let thin = RangeQuery { step: 60, ..query(T - 60, T + 60) };
    assert_eq!(frames(history.query(&t, &thin).unwrap()).len(), 2);
}

#[test]
fn any_period_can_be_asked() {
    let dir = tempfile::tempdir().unwrap();
    let t = Arc::new(line_timetable());
    let mut engine = Engine::new(t.clone(), Arc::default(), &carriers());
    let history = History::open(dir.path(), i64::MAX).unwrap();
    assert_eq!(history.range(), None);
    for time in [T + 120, T + 900] {
        record(&history, &mut engine, time);
    }
    assert_eq!(history.range(), Some((T + 120, T + 900)), "the first frame, not its block");
    let edges = [i64::MIN / 2, -1, 0, T - 5_000, T, T + 899, T + 90_000, i64::MAX / 2];
    for from in edges {
        for to in edges {
            history.query(&t, &query(from, to)).unwrap();
        }
    }
}

#[test]
fn exact_blocks_are_written_again_with_their_links() {
    let dir = tempfile::tempdir().unwrap();
    let t = Arc::new(line_timetable());
    let mut engine = Engine::new(t.clone(), Arc::default(), &carriers());
    let history = History::open(dir.path(), i64::MAX).unwrap();
    for time in [T + 870, T + 900, T + 1_800] {
        record(&history, &mut engine, time);
    }
    drop(history);
    // The first version had the same layout under another name.
    let paths = [T, T + 900]
        .map(|s| dir.path().join((s.div_euclid(86_400)).to_string()).join(format!("{s}.bhb")));
    for path in &paths {
        let mut bytes = fs::read(path).unwrap();
        bytes[..4].copy_from_slice(b"BHB1");
        fs::write(path, bytes).unwrap();
    }
    let history = History::open(dir.path(), i64::MAX).unwrap();
    assert_eq!(history.migrate().unwrap(), 2);
    assert_eq!(history.migrate().unwrap(), 0);
    assert!(paths.iter().all(|p| fs::read(p).unwrap().starts_with(b"BHB2")));
    let served = frames(history.query(&t, &query(T + 870, T + 900)).unwrap());
    assert_eq!(handles(&served[0]), handles(&served[1]), "still linked");
}

#[test]
fn restart_keeps_the_current_block_then_purge_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let t = Arc::new(line_timetable());
    let mut engine = Engine::new(t.clone(), Arc::default(), &carriers());
    let history = History::open(dir.path(), i64::MAX).unwrap();
    record(&history, &mut engine, T);
    drop(history);
    let history = History::open(dir.path(), i64::MAX).unwrap();
    record(&history, &mut engine, T + 30);
    assert_eq!(frames(history.query(&t, &query(T, T + 60)).unwrap()).len(), 2);
    record(&history, &mut engine, T + 900);
    assert!(history.block_path(T).exists());
    assert_eq!(history.purge(T + 899).unwrap(), 0);
    assert_eq!(history.purge(T + 900).unwrap(), 1);
    assert!(!history.block_path(T).exists());
    assert_eq!(history.range(), Some((T + 900, T + 900)));
}

#[test]
fn several_days_are_purged_with_their_folders() {
    const DAY_LENGTH: i64 = 86_400;
    let dir = tempfile::tempdir().unwrap();
    let t = Arc::new(line_timetable());
    let mut engine = Engine::new(t.clone(), Arc::default(), &carriers());
    let history = History::open(dir.path(), i64::MAX).unwrap();
    for day in 0..5 {
        for offset in [0, 900, 7_200] {
            record(&history, &mut engine, T + day * DAY_LENGTH + offset);
        }
    }
    let files = || -> usize {
        let folders = fs::read_dir(dir.path()).unwrap().flatten();
        folders.filter_map(|f| fs::read_dir(f.path()).ok()).map(Iterator::count).sum()
    };
    assert_eq!(files(), 14, "the last block is still open");
    // Three days and a half are kept.
    let limit = T + DAY_LENGTH + DAY_LENGTH / 2;
    assert_eq!(history.purge(limit).unwrap(), 6);
    assert_eq!((history.purge(limit).unwrap(), files()), (0, 8));
    let kept = Some((T + 2 * DAY_LENGTH, T + 4 * DAY_LENGTH + 7_200));
    assert_eq!(history.range(), kept);
    drop(history);
    let history = History::open(dir.path(), i64::MAX).unwrap();
    assert_eq!(history.range(), kept);
    let gone = history.query(&t, &query(T, T + 900)).unwrap();
    assert!(gone.is_empty());
}

#[test]
fn a_failed_write_keeps_the_block_for_the_next_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let t = Arc::new(line_timetable());
    let mut engine = Engine::new(t.clone(), Arc::default(), &carriers());
    let history = History::open(dir.path(), i64::MAX).unwrap();
    record(&history, &mut engine, T);
    record(&history, &mut engine, T + 30);
    // The day folder cannot be created: a file is in the way.
    let folder = history.block_path(T).parent().unwrap().to_owned();
    fs::write(&folder, "").unwrap();
    engine.set_vehicles("tec", T + 900, vec![vehicle("tec:1-A", 4.01, T + 900)]);
    assert!(history.record(&engine.refresh(T + 900)).is_err());
    assert_eq!(frames(history.query(&t, &query(T, T + 60)).unwrap()).len(), 2);
    fs::remove_file(&folder).unwrap();
    record(&history, &mut engine, T + 930);
    assert_eq!(frames(history.query(&t, &query(T, T + 60)).unwrap()).len(), 2);
    assert_eq!(frames(history.query(&t, &query(T + 900, T + 960)).unwrap()).len(), 1);
}

#[test]
fn frames_recorded_after_a_torn_journal_survive_the_next_restart() {
    let dir = tempfile::tempdir().unwrap();
    let t = Arc::new(line_timetable());
    let mut engine = Engine::new(t.clone(), Arc::default(), &carriers());
    let history = History::open(dir.path(), i64::MAX).unwrap();
    record(&history, &mut engine, T);
    record(&history, &mut engine, T + 30);
    let path = history.journal_path();
    drop(history);
    // The machine stopped in the middle of the second frame.
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, &bytes[..bytes.len() - 5]).unwrap();
    let history = History::open(dir.path(), i64::MAX).unwrap();
    record(&history, &mut engine, T + 60);
    record(&history, &mut engine, T + 90);
    drop(history);
    let history = History::open(dir.path(), i64::MAX).unwrap();
    assert_eq!(frames(history.query(&t, &query(T, T + 90)).unwrap()).len(), 3);
}

#[test]
fn a_damaged_block_does_not_hide_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let t = Arc::new(line_timetable());
    let mut engine = Engine::new(t.clone(), Arc::default(), &carriers());
    let history = History::open(dir.path(), i64::MAX).unwrap();
    for time in [T, T + 900, T + 1_800] {
        record(&history, &mut engine, time);
    }
    fs::write(history.block_path(T), "damaged").unwrap();
    assert_eq!(frames(history.query(&t, &query(T, T + 1_800)).unwrap()).len(), 2);
}

/// One feed dated next month stopped the recording until then, even after a restart.
#[test]
fn a_date_in_the_future_does_not_stop_the_recording() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = Engine::new(Arc::new(line_timetable()), Arc::default(), &carriers());
    let month = 30 * 86_400;
    let history = History::open(dir.path(), T).unwrap();
    record(&history, &mut engine, T);
    engine.set_vehicles("tec", T + month, vec![vehicle("tec:1-A", 4.01, T + 30)]);
    history.record(&engine.refresh(T + 30)).unwrap();
    record(&history, &mut engine, T + 60);
    let seen = |history: &History, from| {
        frames(history.query(&line_timetable(), &query(from, T + 200)).unwrap()).len()
    };
    assert_eq!(seen(&history, T), 3);
    drop(history);

    // A block and a journal written by a clock that was wrong.
    let wrong = History::open(dir.path(), i64::MAX).unwrap();
    record(&wrong, &mut engine, T + month);
    drop(wrong);
    let history = History::open(dir.path(), T + BLOCK_SECONDS).unwrap();
    record(&history, &mut engine, T + BLOCK_SECONDS);
    assert_eq!(history.range(), Some((T, T + BLOCK_SECONDS)));
}
