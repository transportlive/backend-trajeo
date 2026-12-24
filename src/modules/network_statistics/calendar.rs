//! Working days and the others, in Belgium.

use jiff::civil::Date;

use super::model::DayFilter;
use crate::core::time::{Day, date_from_day, day_from_date, iso_weekday};

/// Month and day of the legal public holidays with a fixed date.
const FIXED: [(i8, i8); 7] = [(1, 1), (5, 1), (7, 21), (8, 15), (11, 1), (11, 11), (12, 25)];
/// Easter Monday, Ascension, Whit Monday, in days after Easter.
const AFTER_EASTER: [Day; 3] = [1, 39, 50];

/// Gregorian Easter Sunday (Meeus, Jones and Butcher).
fn easter(year: i16) -> Day {
    let y = i32::from(year);
    let (a, b, c) = (y % 19, y / 100, y % 100);
    let g = (b - (b + 8) / 25 + 1) / 3;
    let h = (19 * a + b - b / 4 - g + 15) % 30;
    let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let sum = h + l - 7 * m + 114;
    let date = Date::new(year, (sum / 31) as i8, (sum % 31 + 1) as i8);
    date.map_or(0, day_from_date)
}

/// School holidays are not known here: they differ between the communities.
pub fn is_working(day: Day) -> bool {
    let date = date_from_day(day);
    let fixed = FIXED.contains(&(date.month(), date.day()));
    let moving = AFTER_EASTER.contains(&(day - easter(date.year())));
    iso_weekday(day) <= 5 && !fixed && !moving
}

impl DayFilter {
    pub fn keeps(self, day: Day) -> bool {
        match self {
            Self::All => true,
            Self::Working => is_working(day),
            Self::Resting => !is_working(day),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::time::parse_iso_date;

    #[test]
    fn belgian_holidays() {
        let day = |text| parse_iso_date(text).unwrap();
        for holiday in [
            "2027-01-01",
            "2027-03-29",
            "2027-05-06",
            "2027-05-17",
            "2026-12-25",
            "2028-04-17",
            "2024-04-01",
            "2027-07-21",
        ] {
            assert!(!is_working(day(holiday)), "{holiday}");
        }
        for working in ["2027-03-26", "2027-05-07", "2026-12-24", "2028-02-29"] {
            assert!(is_working(day(working)), "{working}");
        }
        assert!(!is_working(day("2027-03-27")), "a Saturday");
        assert!(DayFilter::Resting.keeps(day("2027-03-28")));
    }
}
