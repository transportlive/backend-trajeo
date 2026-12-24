use super::archive::{REJECTED_SECONDS, check_replacement, rejected_etag};
use super::upstream::backoff;
use crate::testing::{DAY, line_timetable};

#[test]
fn backoff_grows_and_is_capped() {
    assert!(backoff(15.0, 1) >= 30.0 && backoff(15.0, 2) >= 60.0);
    assert!(backoff(15.0, 40) <= 144.0 && backoff(600.0, 3) >= 600.0);
}

#[test]
fn a_refused_archive_is_remembered_for_a_day() {
    let note = "1000\n\"abc\"";
    assert_eq!(rejected_etag(note, 1_500), Some("\"abc\""));
    assert_eq!(rejected_etag(note, 1_000 + REJECTED_SECONDS), None);
    assert_eq!(rejected_etag("", 0), None);
}

#[test]
fn a_truncated_timetable_is_refused() {
    let old = line_timetable();
    let mut new = line_timetable();
    assert!(check_replacement(&old, &new, DAY).is_ok());
    assert!(check_replacement(&old, &new, DAY + 100).is_err());
    new.trips.truncate(1);
    assert!(check_replacement(&old, &new, DAY).is_err());
}
