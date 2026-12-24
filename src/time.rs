//! Service days and Europe/Brussels local time.

use jiff::civil::{Date, date};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};

/// Days since 1970-01-01, naming a service day.
pub type Day = i32;

const DAY_SECONDS: i64 = 86_400;
const EPOCH: Date = date(1970, 1, 1);
/// Rules built into the binary: the image has no time zone files.
static BRUSSELS: TimeZone = jiff::tz::get!("Europe/Brussels");

pub fn day_from_date(date: Date) -> Day {
    EPOCH.until(date).map_or(0, |span| span.get_days())
}

pub fn date_from_day(day: Day) -> Date {
    Span::new().try_days(day).map_or(EPOCH, |span| EPOCH.saturating_add(span))
}

/// Parses a GTFS date (`YYYYMMDD`). Surrounding spaces are accepted: the feed has some.
pub fn parse_gtfs_date(text: &str) -> Option<Day> {
    let text = text.trim();
    if text.len() != 8 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    civil(&text[0..4], &text[4..6], &text[6..8])
}

fn civil(year: &str, month: &str, day: &str) -> Option<Day> {
    let date = Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    date.ok().map(day_from_date)
}

/// `YYYY-MM-DD`.
pub fn format_day(day: Day) -> String {
    date_from_day(day).to_string()
}

pub fn parse_iso_date(text: &str) -> Option<Day> {
    let digits = |t: &str, length| t.len() == length && t.bytes().all(|b| b.is_ascii_digit());
    let (year, rest) = text.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    let valid = digits(year, 4) && digits(month, 2) && digits(day, 2);
    valid.then(|| civil(year, month, day)).flatten()
}

/// Seconds between UTC and the clocks in Brussels at an instant.
fn offset(ts: i64) -> i64 {
    Timestamp::from_second(ts).map_or(0, |t| i64::from(BRUSSELS.to_offset(t).seconds()))
}

/// Origin of GTFS times for a service day: noon minus twelve hours. It differs
/// from midnight by one hour on the two days when the clocks change.
pub fn service_origin(day: Day) -> i64 {
    // The clocks change at 01:00 UTC: noon in UTC and noon in Brussels are on
    // the same side of the change.
    let midnight = i64::from(day) * DAY_SECONDS;
    midnight - offset(midnight + DAY_SECONDS / 2)
}

/// Seconds since 1970 as shown on a clock in Brussels.
fn local(ts: i64) -> i64 {
    // Beyond the year 9999 nothing here has a meaning.
    let ts = ts.clamp(-60_000_000_000, 253_402_207_200);
    ts + offset(ts)
}

pub fn local_day(ts: i64) -> Day {
    local(ts).div_euclid(DAY_SECONDS) as Day
}

/// Minutes since local midnight, as shown on a clock.
pub fn local_minutes(ts: i64) -> u16 {
    (local(ts).rem_euclid(DAY_SECONDS) / 60) as u16
}

pub fn local_hour(ts: i64) -> u8 {
    (local(ts).rem_euclid(DAY_SECONDS) / 3_600) as u8
}

/// ISO weekday, 1 = Monday. 1970-01-01 was a Thursday.
pub fn iso_weekday(day: Day) -> u8 {
    ((i64::from(day) + 3).rem_euclid(7) + 1) as u8
}

/// `YYYY-MM` in local time.
pub fn local_month(ts: i64) -> String {
    month_of(local_day(ts))
}

pub fn month_of(day: Day) -> String {
    let date = date_from_day(day);
    format!("{:04}-{:02}", date.year(), date.month())
}

/// First day of the month of this day.
pub fn month_start(day: Day) -> Day {
    day + 1 - Day::from(date_from_day(day).day())
}

/// The same date some months earlier.
pub fn months_before(day: Day, months: i32) -> Day {
    day_from_date(date_from_day(day).saturating_sub(Span::new().months(months)))
}

/// Unix time of a local clock time. In the spring gap, the next valid hour.
pub fn local_time_on(day: Day, hour: i8) -> i64 {
    let time = date_from_day(day).at(hour, 0, 0, 0).to_zoned_datetime(BRUSSELS.clone());
    time.map_or(i64::from(day) * DAY_SECONDS, |t| t.timestamp().as_second())
}

/// Whole years between a birth date and a day, using civil dates.
pub fn age_on(birth: Day, today: Day) -> i32 {
    let (born, now) = (date_from_day(birth), date_from_day(today));
    let had_birthday = (now.month(), now.day()) >= (born.month(), born.day());
    i32::from(now.year()) - i32::from(born.year()) - i32::from(!had_birthday)
}

/// Parses a GTFS time (`H:MM:SS`, may exceed 24 h) into seconds.
pub fn parse_gtfs_time(text: &[u8]) -> Option<u32> {
    let text = text.trim_ascii();
    let mut parts = [0u32; 3];
    let mut index = 0;
    let mut digits = 0;
    for &byte in text {
        match byte {
            b'0'..=b'9' => {
                parts[index] = parts[index].checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
                digits += 1;
            }
            b':' if index < 2 && digits > 0 => {
                index += 1;
                digits = 0;
            }
            _ => return None,
        }
    }
    let [hours, minutes, seconds] = parts;
    (index == 2 && digits > 0 && minutes < 60 && seconds < 60 && hours < 100)
        .then_some(hours * 3600 + minutes * 60 + seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Day {
        parse_iso_date(text).unwrap()
    }

    #[test]
    fn dates_round_trip() {
        assert_eq!(day("1970-01-01"), 0);
        assert_eq!(parse_gtfs_date(" 20270305"), Some(day("2027-03-05")));
        assert_eq!(format_day(day("2026-12-23")), "2026-12-23");
        assert_eq!(parse_gtfs_date("20261340"), None);
        assert_eq!(iso_weekday(day("2026-12-23")), 3);
    }

    #[test]
    fn service_origin_is_midnight_on_normal_days() {
        // 2026-12-23 00:00 in Brussels is 23:00 UTC the day before.
        assert_eq!(service_origin(day("2026-12-23")), 1_797_980_400);
        assert_eq!(service_origin(day("2026-12-24")) - service_origin(day("2026-12-23")), 86_400);
    }

    #[test]
    fn service_origin_on_clock_changes() {
        // Spring: 23 h long day, so noon minus 12 h is 23:00 the evening before.
        let spring = day("2026-03-29");
        assert_eq!(service_origin(spring), local_time_on(spring - 1, 23));
        // A bus at 08:00 leaves at 08:00 on the clock.
        assert_eq!(local_minutes(service_origin(spring) + 8 * 3600), 8 * 60);
        // Autumn: 25 h long day, the origin is 01:00 summer time.
        let autumn = day("2026-10-25");
        assert_eq!(service_origin(autumn), local_time_on(autumn, 0) + 3600);
        assert_eq!(local_minutes(service_origin(autumn) + 8 * 3600), 8 * 60);
    }

    #[test]
    fn clocks_change_at_the_right_second() {
        // 2027-03-28 and 2027-10-31, both at 01:00 UTC.
        for (change, before, after) in [(1_806_195_600, 1, 3), (1_824_944_400, 2, 2)] {
            assert_eq!(local_hour(change - 1), before);
            assert_eq!(local_hour(change), after);
            assert_eq!(local_minutes(change - 1) % 60, 59);
        }
        assert_eq!(local_time_on(day("2027-03-28"), 2), 1_806_195_600, "02:00 does not exist");
        assert_eq!(local_day(service_origin(day("2027-10-31"))), day("2027-10-31"));
        assert_eq!(local_day(i64::MAX), day("9999-12-30"), "the last day that is supported");
        assert_eq!(local_month(1_798_758_000), "2027-01", "midnight in Brussels, not in UTC");
        assert_eq!(iso_weekday(day("1969-12-31")), 3);
        assert_eq!(parse_iso_date("2026-02-30"), None);
        assert_eq!(parse_iso_date("2026-2-3"), None);
    }

    #[test]
    fn times_after_midnight() {
        assert_eq!(parse_gtfs_time(b"25:34:20"), Some(92_060));
        assert_eq!(parse_gtfs_time(b" 5:08:00"), Some(18_480));
        assert_eq!(parse_gtfs_time(b"05:08"), None);
        assert_eq!(parse_gtfs_time(b"05:61:00"), None);
        assert_eq!(parse_gtfs_time(b""), None);
    }

    #[test]
    fn age_uses_the_exact_birthday() {
        assert_eq!(age_on(day("2013-12-24"), day("2026-12-23")), 12);
        assert_eq!(age_on(day("2013-12-23"), day("2026-12-23")), 13);
    }
}
