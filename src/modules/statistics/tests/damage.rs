//! What a failing disk or a damaged file does to the statistics.

use super::*;

fn one_measure(day: Day) -> (i64, Quarter) {
    let measure = Measure {
        stop: "tec:S".into(),
        route: "tec:R".into(),
        minute: 720,
        delay: Some(60),
        main: true,
    };
    (local_time_on(day, 12), Quarter { steps: 1, measures: vec![measure], ..<_>::default() })
}

/// Names in a folder, without those of whole files.
fn set_aside(dir: &std::path::Path, folder: &str) -> usize {
    let names = fs::read_dir(dir.join(folder)).unwrap().map(|e| e.unwrap().file_name());
    names.filter(|name| name.to_str().unwrap().contains(".damaged")).count()
}

/// Stands for any error of the disk: the file is there and cannot be read.
fn make_unreadable(path: &std::path::Path) -> std::path::PathBuf {
    let kept = path.with_extension("kept");
    fs::rename(path, &kept).unwrap();
    std::os::unix::fs::symlink(path.file_name().unwrap(), path).unwrap();
    assert!(fs::read(path).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound));
    kept
}

#[test]
fn an_error_of_the_disk_never_replaces_a_day() {
    let dir = tempfile::tempdir().unwrap();
    let stats = Stats::open(dir.path(), 0).unwrap();
    let (noon, quarter) = one_measure(DAY);
    stats.write(&[(noon, quarter.clone())]).unwrap();
    let detail = dir.path().join("detail").join(format!("{}.bsd", format_day(DAY)));
    let kept = make_unreadable(&detail);

    let later = noon + BLOCK_SECONDS;
    let refused = Stats::open(dir.path(), later + BLOCK_SECONDS).is_err();
    assert!(refused, "an empty quarter would replace the one of the file");
    let other = tempfile::tempdir().unwrap();
    let stats = Stats::open(other.path(), later).unwrap();
    fs::remove_dir_all(other.path().join("detail")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("detail"), other.path().join("detail")).unwrap();
    stats.observe(later, quarter.measures.clone());
    assert!(stats.flush().is_err());
    assert!(stats.tick(later + BLOCK_SECONDS, true).is_err(), "the quarter waits");
    assert_eq!(set_aside(dir.path(), "detail"), 0);

    // The disk answers again.
    fs::rename(kept, &detail).unwrap();
    stats.flush().unwrap();
    let (_, times) = stats.stop_times(DAY, &["tec:S".into()]).unwrap();
    assert_eq!(times.len(), 2, "both quarters are there");
}

#[test]
fn an_error_of_the_disk_never_deletes_a_day() {
    let dir = tempfile::tempdir().unwrap();
    let stats = Stats::open(dir.path(), 0).unwrap();
    let old = parse_iso_date("2026-10-05").unwrap();
    let quarters: Vec<_> = (old..old + 6).map(one_measure).collect();
    stats.write(&quarters).unwrap();
    let hourly = stats.path(HOURLY, old);
    let kept = make_unreadable(&hourly);
    assert!(stats.purge(DAY, 30).is_err());
    assert!(hourly.symlink_metadata().is_ok(), "not deleted");
    assert!(stats.month(month_of_day(old)).is_none(), "the month waits for all its days");
    fs::rename(kept, &hourly).unwrap();
    stats.purge(DAY, 30).unwrap();
    let month = stats.month(month_of_day(old)).unwrap();
    assert_eq!(month.route("tec:R").unwrap()[&12].0.count(), 6);
}

fn month_of_day(day: Day) -> Day {
    crate::core::time::month_start(day)
}

#[test]
fn damaged_statistics_are_set_aside_for_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let stats = Stats::open(dir.path(), 0).unwrap();
    stats.write(&[one_measure(DAY)]).unwrap();
    let detail = dir.path().join("detail").join(format!("{}.bsd", format_day(DAY)));
    fs::write(&detail, "not statistics").unwrap();
    let (noon, quarter) = one_measure(DAY);
    stats.write(&[(noon + BLOCK_SECONDS, quarter)]).unwrap();
    assert_eq!((set_aside(dir.path(), "detail"), set_aside(dir.path(), "hourly")), (1, 1));
    assert_eq!(stats.stop_times(DAY, &["tec:S".into()]).unwrap().1.len(), 1);

    // A day damaged in the middle leaves its month without stopping it.
    let old = parse_iso_date("2026-10-05").unwrap();
    stats.write(&(old..old + 7).map(one_measure).collect::<Vec<_>>()).unwrap();
    let hourly = stats.path(HOURLY, old);
    let mut bytes = fs::read(&hourly).unwrap();
    let end = bytes.len() - 6;
    bytes[end] ^= 0xff;
    fs::write(&hourly, bytes).unwrap();
    stats.purge(DAY, 30).unwrap();
    assert_eq!(set_aside(dir.path(), "hourly"), 2);
    let month = stats.month(month_of_day(old)).unwrap();
    assert_eq!(month.route("tec:R").unwrap()[&12].0.count(), 6);

    stats.purge(DAY + 31, 30).unwrap();
    assert_eq!((set_aside(dir.path(), "detail"), set_aside(dir.path(), "hourly")), (0, 0));
}
