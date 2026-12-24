//! The quarters in files of their own count like those of the files of the day.

use super::*;

/// Names of the files of a folder that are not whole days.
fn pieces(dir: &std::path::Path, folder: &str) -> usize {
    let names = fs::read_dir(dir.join(folder)).unwrap().map(|e| e.unwrap().file_name());
    names.filter(|name| name.to_str().unwrap().contains(".q")).count()
}

fn everything(stats: &Stats, days: std::ops::RangeInclusive<Day>) -> String {
    let stops: Vec<String> = (0..5).map(|i| format!("tec:S{i}")).collect();
    let mut out = String::new();
    for day in days {
        let Some(hours) = stats.hours(day) else { continue };
        out += &format!("{day} {:?} {:?}", hours.steps, hours.network);
        let rows = hours.stops(&stops).unwrap();
        out += &format!("{:?}", rows);
        for route in ["tec:R0", "tec:R1", "tec:R2"] {
            out += &format!("{:?}", hours.route(route).unwrap());
        }
        let (steps, times) = stats.stop_times(day, &stops).unwrap();
        let mut times: Vec<String> = times.iter().map(|time| format!("{time:?}")).collect();
        times.sort_unstable();
        out += &format!("{steps} {times:?}\n");
    }
    out
}

/// Fed as the service does, with flushes, restarts and nights, against the same
/// quarters written at once in the files of their days.
#[test]
fn a_day_in_pieces_answers_like_a_whole_one() {
    let from = local_time_on(DAY - 1, 9);
    let list = quarters(21, from, local_time_on(DAY, 14));
    let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let whole = Stats::open(other.path(), 0).unwrap();
    let mut stats = Stats::open(dir.path(), from).unwrap();
    let mut most = 0;
    for (at, (start, quarter)) in list.iter().enumerate() {
        // Without the reports: they have a count and no list.
        let quarter = Quarter { crowding: <_>::default(), ..quarter.clone() };
        for step in (0..30).filter(|step| quarter.steps >> step & 1 == 1) {
            stats.tick(start + step * 30, true).unwrap();
        }
        let (first, second) = quarter.measures.split_at(quarter.measures.len() / 2);
        stats.observe(start + 100, first.to_vec());
        stats.flush().unwrap();
        if at % 11 == 5 {
            stats = Stats::open(dir.path(), start + 200).unwrap();
        }
        stats.observe(start + 600, second.to_vec());
        stats.flush().unwrap();
        whole.write(&[(*start, quarter)]).unwrap();
        most = most.max(pieces(dir.path(), "detail"));
        if at % 7 == 0 {
            assert_eq!(everything(&stats, DAY - 1..=DAY), everything(&whole, DAY - 1..=DAY));
        }
    }
    assert!((5..=9).contains(&most), "{most} pieces");
    stats.tick(local_time_on(DAY + 1, 0) + 20, false).unwrap();
    assert_eq!((pieces(dir.path(), "detail"), pieces(dir.path(), "hourly")), (0, 0));
    for day in [DAY - 1, DAY] {
        let read = |stats: &Stats| fs::read(stats.path(HOURLY, day)).unwrap();
        assert!(read(&stats) == read(&whole), "the same bytes");
    }
}

/// The service may stop after the files of the day are written and before those
/// of the quarters are deleted.
#[test]
fn pieces_already_joined_are_not_counted_twice() {
    let dir = tempfile::tempdir().unwrap();
    let noon = local_time_on(DAY, 12);
    let measure = |minute| Measure {
        stop: "tec:S".into(),
        route: "tec:R".into(),
        minute,
        delay: Some(60),
        main: true,
    };
    let stats = Stats::open(dir.path(), noon).unwrap();
    stats.observe(noon, vec![measure(720)]);
    stats.tick(noon + BLOCK_SECONDS, true).unwrap();
    let kept: Vec<_> = ["detail", "hourly"]
        .into_iter()
        .flat_map(|folder| fs::read_dir(dir.path().join(folder)).unwrap())
        .map(|entry| entry.unwrap().path())
        .map(|path| (path.clone(), fs::read(path).unwrap()))
        .collect();
    assert_eq!(kept.len(), 2);
    drop(stats);
    drop(Stats::open(dir.path(), noon + 2 * BLOCK_SECONDS).unwrap());
    assert_eq!(pieces(dir.path(), "detail"), 0);
    kept.iter().for_each(|(path, bytes)| fs::write(path, bytes).unwrap());

    let stats = Stats::open(dir.path(), noon + 2 * BLOCK_SECONDS).unwrap();
    assert_eq!(stats.hours(DAY).unwrap().route("tec:R").unwrap()[&12].0.count(), 1);
    assert_eq!(stats.stop_times(DAY, &["tec:S".into()]).unwrap().1.len(), 1);

    // A damaged piece leaves its day without taking the others with it.
    stats.observe(noon + 2 * BLOCK_SECONDS, vec![measure(750)]);
    stats.tick(noon + 3 * BLOCK_SECONDS, true).unwrap();
    let piece = fs::read_dir(dir.path().join("detail")).unwrap().map(|e| e.unwrap().path());
    let piece = piece.filter(|p| p.to_str().unwrap().contains(".q")).collect::<Vec<_>>();
    fs::write(&piece[0], "not statistics").unwrap();
    drop(stats);
    let stats = Stats::open(dir.path(), noon + 4 * BLOCK_SECONDS).unwrap();
    assert_eq!(stats.hours(DAY).unwrap().route("tec:R").unwrap()[&12].0.count(), 1);
}
