use super::super::model::{Period, Unit};
use super::day;
use crate::core::time::{date_from_day, format_day};

fn period(text: &str) -> Period {
    Period::parse(text).unwrap_or_else(|| panic!("{text}"))
}

#[test]
fn every_day_is_in_one_period_of_each_unit() {
    let (from, to) = (day("2020-01-01"), day("2045-12-31"));
    for unit in Unit::ALL {
        let mut expected = Period::of(unit, from);
        for day in from..=to {
            let found = Period::of(unit, day);
            if found != expected {
                assert_eq!(found, expected.next(), "no hole between two periods");
                assert_eq!((found.previous(), expected.span().to), (expected, day - 1));
                expected = found;
            }
            assert!((found.from..=found.span().to).contains(&day));
            if (2021..=2044).contains(&date_from_day(day).year()) {
                assert_eq!(period(&found.to_string()), found);
            }
        }
    }
}

#[test]
fn iso_weeks_cross_the_years() {
    // 2026 has 53 weeks; the last one ends on Sunday 3 January 2027.
    let week = Period::of(Unit::Week, day("2027-01-01"));
    assert_eq!(week.to_string(), "2026-W53");
    assert_eq!((format_day(week.from).as_str(), week.year()), ("2026-12-28", 2026));
    assert_eq!(week.next().to_string(), "2027-W01");
    assert_eq!(week.in_year(2027), None, "2027 has 52 weeks");
    // 30 December 2024 is already in 2025.
    assert_eq!(Period::of(Unit::Week, day("2024-12-30")).to_string(), "2025-W01");
    assert_eq!(period("2027-W12").in_year(2028).unwrap().to_string(), "2028-W12");
    assert_eq!(period("2027-W12").parts().len(), 7);
}

#[test]
fn a_day_is_compared_with_the_same_weekday() {
    let friday = period("2027-03-05");
    assert_eq!(friday.in_year(2028).unwrap().to_string(), "2028-03-03", "a Friday too");
    assert_eq!(friday.compared().to_string(), "2027-02-26");
    assert_eq!(period("2028-02-29").in_year(2027).unwrap().to_string(), "2027-03-02");
}

#[test]
fn leap_years() {
    assert_eq!(period("2028-02").parts().len(), 29);
    assert_eq!(period("2027-02").parts().len(), 28);
    assert_eq!(period("2028").span().to - period("2028").from, 365);
    assert_eq!(period("2028").parts().len(), 12);
    let cut = |text: &str, model: &str, last: &str| {
        let span = period(text).first_part(period(model), day(last));
        format_day(span.to)
    };
    assert_eq!(cut("2027", "2028", "2028-02-29"), "2027-02-28");
    assert_eq!(cut("2028", "2027", "2027-02-28"), "2028-02-28");
    assert_eq!(cut("2028", "2027", "2027-12-30"), "2028-12-30");
    assert_eq!(cut("2028", "2027", "2027-12-31"), "2028-12-31", "both are over");
    assert_eq!(cut("2027-02", "2027-03", "2027-03-30"), "2027-02-28");
    assert_eq!(cut("2027-02", "2027-03", "2027-03-10"), "2027-02-10");
    assert_eq!(cut("2026-W12", "2027-W12", "2027-03-24"), "2026-03-18", "Monday to Wednesday");
}

#[test]
fn bad_names_are_refused() {
    for text in [
        "",
        "27",
        "2027-",
        "2027-13",
        "2027-00",
        "2027-W00",
        "2027-W53",
        "2027-w12",
        "2027-W1",
        "2027-02-29",
        "2027-3-1",
        "1999",
        "2200",
        "+027",
        "2027-W012",
        "20é7",
        "2027-é1",
        "2027é",
    ] {
        assert_eq!(Period::parse(text), None, "{text}");
    }
}
