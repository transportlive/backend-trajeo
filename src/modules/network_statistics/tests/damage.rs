use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use super::super::container::{Container, assemble, write_text};
use super::super::directory::MAX_LINES;
use super::super::journal;
use super::super::model::{Period, Scope};
use super::super::report::Subject;
use super::*;
use crate::core::files::{ReadError, compress};
use crate::core::geo::write_varint;
use crate::core::time::{format_day, local_day};

/// Trips and coverage of a period, for the network and each line.
fn state(stats: &NetworkStatistics, text: &str) -> Vec<(u64, u64, u32, i64)> {
    let span = Period::parse(text).unwrap().span();
    let subjects = std::iter::once(Subject::Network).chain((0..4).map(Subject::Line));
    let read = |subject| {
        let sums = stats.sums(subject, &Scope::default(), span, &[], &AtomicBool::new(false));
        let total = sums.unwrap().total;
        let coverage = (total.coverage * 1e6) as i64;
        (total.cell.measured(), total.cell.on_time(), total.cell.cancelled, coverage)
    };
    subjects.map(read).collect()
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let folders = ["journal", "open", "months"].map(|name| dir.join(name));
    let list = folders.iter().flat_map(|f| fs::read_dir(f).unwrap()).map(|e| e.unwrap().path());
    let mut list: Vec<PathBuf> = list.collect();
    list.sort();
    list
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().map(|e| e.unwrap().path()) {
        let target = to.join(entry.file_name().unwrap());
        if entry.is_dir() {
            copy(&entry, &target);
        } else {
            fs::copy(&entry, &target).unwrap();
        }
    }
}

fn flip(path: &Path, at: usize) {
    let mut bytes = fs::read(path).unwrap();
    let at = at.min(bytes.len() - 1);
    bytes[at] ^= 0x55;
    fs::write(path, bytes).unwrap();
}

#[test]
fn a_restart_loses_nothing_that_was_written() {
    let events = events(12, day("2027-01-28"), day("2027-02-03"));
    let (one, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let expected = state(&fill(one.path(), &events), "2027");
    // Stopped and started again every five hours or so, in the middle of a quarter.
    for part in events.chunks(150) {
        let stats = open(other.path(), part[0].0);
        play(&stats, part);
        stats.flush(part[part.len() - 1].0).unwrap();
    }
    let end = events[events.len() - 1].0 + 900;
    let stats = open(other.path(), end);
    stats.flush(end).unwrap();
    let found = state(&stats, "2027");
    let trips = |state: &[(u64, u64, u32, i64)]| state.iter().map(|s| s.0).collect::<Vec<_>>();
    assert_eq!(trips(&found), trips(&expected));
    assert!((found[0].3 - expected[0].3).abs() < 30_000, "only the minutes around a restart");
}

/// The last record of the day is cut anywhere, as after a power cut.
#[test]
fn a_cut_journal_keeps_its_whole_records() {
    let dir = tempfile::tempdir().unwrap();
    let today = day("2027-02-02");
    let events = events(5, today, today);
    let stats = open(dir.path(), events[0].0);
    play(&stats, &events[..400]);
    let path = stats.files.journal(today);
    drop(stats);
    let bytes = fs::read(&path).unwrap();
    let whole = journal::read(&path).unwrap();
    let mut counts = Vec::new();
    for length in (0..=bytes.len()).rev() {
        fs::write(&path, &bytes[..length]).unwrap();
        let read = journal::read(&path).unwrap();
        assert!(read.iter().all(|(start, quarter)| {
            // An earlier writing of the same quarter can stand in for the last one.
            whole.get(start).is_some_and(|w| w.counts.len() >= quarter.counts.len())
        }));
        counts.push(read.len());
    }
    assert!(counts.is_sorted_by(|a, b| a >= b) && counts[0] == whole.len());
    // Zeros at the end, then new records: they are read again.
    let mut torn = bytes[..bytes.len() - 3].to_vec();
    torn.extend([0; 40]);
    fs::write(&path, &torn).unwrap();
    let last = *whole.last_key_value().unwrap().0;
    let quarter = &whole[&last];
    journal::append(&path, &[(last, quarter)]).unwrap();
    assert_eq!(journal::read(&path).unwrap(), whole);
    // A damaged record in the middle costs that record only.
    flip(&path, 30);
    assert!(journal::read(&path).unwrap().len() >= whole.len() - 1);
}

/// Each state in which a crash can leave the folder leads to the same figures.
#[test]
fn a_crash_between_two_files_is_repaired() {
    let dir = tempfile::tempdir().unwrap();
    let events = events(8, day("2027-01-20"), day("2027-02-02"));
    let end = events[events.len() - 1].0 + 900;
    let stats = open(dir.path(), events[0].0);
    let mut snapshots = Vec::new();
    let mut known = files(dir.path());
    let mut last = events[0].0;
    for (now, carrier, trips) in &events {
        if now - last >= 3_000 {
            stats.flush(*now).unwrap();
            last = *now;
            // Days and months change file around midnight.
            let list = files(dir.path());
            if list != known {
                let copied = tempfile::tempdir().unwrap();
                copy(dir.path(), copied.path());
                snapshots.push((copied, *now));
                known = list;
            }
        }
        stats.count(*now, *now, carrier, trips);
    }
    stats.flush(end).unwrap();
    let expected = state(&stats, "2027");
    assert!(expected[0].0 > 500 && snapshots.len() > 10);
    let finish = |dir: &Path, from: i64| {
        let stats = open(dir, from);
        let rest: Vec<Event> = events.iter().filter(|e| e.0 >= from).cloned().collect();
        play(&stats, &rest);
        stats.flush(end).unwrap();
        let found = state(&stats, "2027");
        found.iter().zip(&expected).for_each(|(a, b)| assert_eq!((a.0, a.1, a.2), (b.0, b.1, b.2)));
    };
    for (copied, now) in &snapshots {
        let root = copied.path();
        for file in files(root) {
            let name = file.file_name().unwrap().to_str().unwrap().to_owned();
            // Between the two renames: only the version of the day before is there.
            if file.parent().unwrap().ends_with("open") && name.ends_with(".nst") {
                let other = tempfile::tempdir().unwrap();
                copy(root, other.path());
                let current = other.path().join("open").join(&name);
                fs::rename(&current, current.with_extension("tmp")).unwrap();
                if current.with_extension("prev").exists() {
                    finish(other.path(), *now);
                }
            }
        }
        finish(root, *now);
    }
}

#[test]
fn a_crash_while_a_month_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    let events = events(8, day("2027-01-20"), day("2027-01-31"));
    let end = local_time_on(day("2027-02-01"), 3);
    let stats = open(dir.path(), events[0].0);
    play(&stats, &events);
    stats.flush(local_time_on(day("2027-01-31"), 23) + 3_000).unwrap();
    let before = tempfile::tempdir().unwrap();
    copy(dir.path(), before.path());
    stats.flush(end).unwrap();
    let expected = state(&stats, "2027-01");
    assert_eq!(files(dir.path()).iter().filter(|f| f.ends_with("2027-01.nst")).count(), 1);
    // The final file is there and the other one still is: the final one wins.
    copy(&before.path().join("open"), &dir.path().join("open"));
    let again = open(dir.path(), end);
    assert_eq!(state(&again, "2027-01"), expected);
    again.flush(end).unwrap();
    assert!(!dir.path().join("open/2027-01.nst").exists());
    assert_eq!(state(&again, "2027-01"), expected);
}

#[test]
fn a_damaged_month_in_progress_is_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let events = events(21, day("2027-02-01"), day("2027-02-12"));
    let expected = state(&fill(dir.path(), &events), "2027-02");
    let end = events[events.len() - 1].0 + 1_000;
    let path = dir.path().join("open/2027-02.nst");
    let size = fs::metadata(&path).unwrap().len() as usize;
    for at in [0, 5, 20, 60, size / 2, size - 1] {
        let other = tempfile::tempdir().unwrap();
        copy(dir.path(), other.path());
        let path = other.path().join("open/2027-02.nst");
        flip(&path, at);
        let stats = open(other.path(), end);
        // The next day is counted as usual; it needs a sound file.
        let next = local_time_on(day("2027-02-13"), 12);
        stats.count(next, next, "red", &[]);
        stats.flush(next).unwrap();
        stats.flush(local_time_on(day("2027-02-14"), 1)).unwrap();
        // The damage was found while adding a day: the call after gives back,
        // from the journal, what the version of the day before lacks.
        stats.flush(local_time_on(day("2027-02-14"), 2)).unwrap();
        let found = state(&stats, "2027-02");
        assert_eq!(found[0].0, expected[0].0, "damage at {at}");
        assert_eq!(found[1].0, expected[1].0, "damage at {at}");
        assert!(path.with_extension("damaged0").exists(), "kept under another name");
    }
}

#[test]
fn a_damaged_final_month_is_a_hole_and_stays_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let events = events(2, day("2027-01-10"), day("2027-03-05"));
    let end = events[events.len() - 1].0 + 900;
    let february = state(&fill(dir.path(), &events), "2027-02");
    let path = dir.path().join("months/2027-01.nst");
    for at in [2, 40, 5_000] {
        flip(&path, at);
        let bytes = fs::read(&path).unwrap();
        let stats = open(dir.path(), end);
        stats.flush(end).unwrap();
        assert_eq!(state(&stats, "2027-02"), february);
        assert!(state(&stats, "2027")[0].0 >= february[0].0);
        assert_eq!(fs::read(&path).unwrap(), bytes, "never erased");
        flip(&path, at);
    }
}

#[test]
fn the_names_of_the_lines_are_found_again() {
    let dir = tempfile::tempdir().unwrap();
    let events = events(2, day("2027-01-30"), day("2027-02-05"));
    fill(dir.path(), &events);
    let end = events[events.len() - 1].0 + 900;
    for _ in 0..2 {
        flip(&dir.path().join("lines.nst"), 30);
        let stats = NetworkStatistics::open(dir.path(), end).unwrap();
        assert_eq!(stats.directory().find("blue:1"), Some(3));
        stats.save_lines().unwrap();
        fs::remove_dir_all(dir.path().join("open")).unwrap();
    }
}

/// A disk that does not answer is not a damaged file: nothing is replaced, and
/// what was counted is written later.
#[test]
fn an_error_of_the_disk_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let today = day("2027-02-10");
    let events = events(6, today - 3, today);
    let stats = open(dir.path(), events[0].0);
    let (before, after): (Vec<Event>, Vec<Event>) =
        events.iter().cloned().partition(|e| local_day(e.0) < today);
    play(&stats, &before);
    stats.flush(after[0].0).unwrap();
    // A folder in the place of the file: opening works, reading fails.
    let journal = dir.path().join("journal").join(format!("{}.nsj", format_day(today)));
    let _ = fs::remove_file(&journal);
    fs::create_dir(&journal).unwrap();
    for (now, carrier, trips) in &after[..100] {
        stats.count(*now, *now, carrier, trips);
    }
    assert!(stats.flush(after[100].0).is_err());
    assert!(stats.flush(after[100].0).is_err());
    fs::remove_dir(&journal).unwrap();
    let month = dir.path().join("open/2027-02.nst");
    let good = fs::read(&month).unwrap();
    play(&stats, &after[100..]);
    // The month in progress cannot be read at the end of the day.
    fs::remove_file(&month).unwrap();
    fs::create_dir(&month).unwrap();
    let end = events[events.len() - 1].0 + 900;
    assert!(stats.flush(end).is_err());
    fs::remove_dir(&month).unwrap();
    fs::write(&month, good).unwrap();
    stats.flush(end).unwrap();
    let direct = tempfile::tempdir().unwrap();
    let expected = state(&fill(direct.path(), &events), "2027-02");
    assert_eq!(state(&stats, "2027-02"), expected);
    assert!(matches!(Container::open(dir.path()), Err(ReadError::Io(_))));
}

/// The same file, with a list of names that cannot be read.
fn spoil_names(path: &Path) {
    let container = Container::open(path).unwrap();
    let parts = (0..container.len()).map(|part| match part {
        2 => compress(b"\xff\xff\xff", 3).unwrap(),
        _ => container.read(part).map(|part| compress(&part, 3).unwrap()).unwrap_or_default(),
    });
    fs::write(path, assemble(&parts.collect::<Vec<_>>())).unwrap();
}

/// The service starts all the same, and the figures of a line never go to another.
#[test]
fn lost_names_do_not_stop_the_service() {
    let dir = tempfile::tempdir().unwrap();
    let events = events(2, day("2027-01-30"), day("2027-02-05"));
    fill(dir.path(), &events);
    let end = events[events.len() - 1].0 + 900;
    // The list, and every copy of it.
    fs::write(dir.path().join("lines.nst"), "damaged").unwrap();
    let months = files(dir.path()).into_iter();
    months
        .filter(|path| path.extension().is_some_and(|e| e != "nsj"))
        .for_each(|p| spoil_names(&p));
    let stats = NetworkStatistics::open(dir.path(), end).unwrap();
    assert_eq!(stats.directory().find("blue:1"), None);
    stats.learn_lines("new", lines);
    let number = stats.directory().find("blue:1").unwrap();
    assert!(number >= 4, "{number}");
    let span = Period::parse("2027").unwrap().span();
    let stop = AtomicBool::new(false);
    let sums = stats.sums(Subject::Line(number), &Scope::default(), span, &[], &stop).unwrap();
    assert_eq!(sums.total.cell.measured(), 0);
}

#[test]
fn a_flood_of_lines_does_not_prevent_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let now = day("2027-02-05") as i64 * 86_400;
    let stats = NetworkStatistics::open(dir.path(), now).unwrap();
    let many = |from: usize| {
        (from..from + MAX_LINES).map(|n| info(&format!("red:{n}"), "bus", "1", "")).collect()
    };
    stats.learn_lines("1", || many(0));
    stats.learn_lines("2", || many(1_000));
    assert_eq!(stats.directory().count(), MAX_LINES);
    stats.save_lines().unwrap();
    let again = NetworkStatistics::open(dir.path(), now).unwrap();
    assert_eq!(again.directory().count(), MAX_LINES);
}

/// As an operator would do it: the ids of all the lines change with each timetable.
#[test]
fn lines_that_change_name_every_time_stop_at_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let now = day("2027-02-05") as i64 * 86_400;
    let mut stats = NetworkStatistics::open(dir.path(), now).unwrap();
    for timetable in 1..=5 {
        let all = (0..55_000).map(|n| {
            info(&format!("red:t{timetable}x{n}"), "bus", &format!("{timetable}x{n}"), "")
        });
        stats.learn_lines(&timetable.to_string(), || all.collect());
        stats.save_lines().unwrap();
        stats = NetworkStatistics::open(dir.path(), now).unwrap();
        assert_eq!(stats.directory().count(), (timetable * 55_000).min(MAX_LINES));
    }
    assert!(stats.directory().find("red:t1x0").is_some(), "the first ones keep their number");
}

/// What a version without the limit may have written: 220,000 lines, in the list
/// and in no other file. The service starts, and counts again.
#[test]
fn a_list_beyond_the_limit_does_not_prevent_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let events = events(2, day("2027-01-30"), day("2027-02-05"));
    fill(dir.path(), &events);
    let end = events[events.len() - 1].0 + 900;
    let mut list = Vec::new();
    write_text(&mut list, "old");
    write_varint(&mut list, MAX_LINES as u64 + 20_000);
    for number in 0..MAX_LINES + 20_000 {
        for text in ["red", "bus", "1", ""] {
            write_text(&mut list, text);
        }
        write_varint(&mut list, 1);
        write_text(&mut list, &format!("red:{number}"));
    }
    let path = dir.path().join("lines.nst");
    fs::write(&path, assemble(&[compress(&list, 3).unwrap()])).unwrap();
    let months = files(dir.path()).into_iter();
    months
        .filter(|p| *p != path && p.extension().is_some_and(|e| e != "nsj"))
        .for_each(|p| spoil_names(&p));
    let stats = NetworkStatistics::open(dir.path(), end).unwrap();
    assert!(stats.directory().count() < MAX_LINES);
    stats.learn_lines("new", lines);
    assert!(stats.directory().find("blue:1").is_some());
}
