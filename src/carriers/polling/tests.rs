use std::time::Duration;

use super::archive::{REJECTED_SECONDS, check_replacement, rejected_etag};
use super::upstream::backoff;
use crate::testing::{DAY, line_timetable};

#[test]
fn backoff_grows_and_is_capped() {
    let period = Duration::from_secs(15);
    let max = Duration::from_secs(120);
    assert!(backoff(period, 1, max) >= Duration::from_secs(30));
    assert!(backoff(period, 2, max) >= Duration::from_secs(60));
    assert!(backoff(period, 40, max) <= max.mul_f64(1.2));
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
