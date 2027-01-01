//! The advice of a commute around a day with a timetable of its own.

use super::*;

/// The timetable of a holiday has minutes that nobody measured: the figures are then
/// those of the next usual day, and its date says so.
#[test]
fn a_commute_is_not_judged_on_the_timetable_of_a_holiday() {
    let t = line_timetable();
    let dir = tempfile::tempdir().unwrap();
    let morning = service_origin(DAY);
    let stats = Stats::open(dir.path(), morning).unwrap();
    // Monday to Saturday. The only bus of the 26th leaves at 9:00, one of its own.
    let commute = Commute {
        from: vec!["tec:A".into()],
        to: vec!["tec:D".into()],
        routes: vec![],
        days: 0b0011_1111,
        earliest: 7 * 60,
        latest: 9 * 60 + 30,
    };
    let holiday = DAY + 3;
    let usual = (holiday + 1..DAY + 14).find(|d| iso_weekday(*d) == 1).unwrap();
    let minutes =
        |day| -> Vec<u16> { commute.departures(&t, day).iter().map(|d| d.arrives).collect() };
    assert!(minutes(holiday).iter().all(|m| !minutes(usual).contains(m)));
    let eve = local_time_on(DAY + 1, 10);
    let ask = || commute.report(&stats, &t, eve, 30);
    // Without any measure, the next day of service.
    assert_eq!(ask().2.departure_date, Some(format_day(holiday)));
    let days = (DAY - 28..=DAY).filter(|d| iso_weekday(*d) <= 5);
    let list: Vec<(i64, Quarter)> = days
        .flat_map(|day| commute.departures(&t, usual).into_iter().map(move |d| (day, d)))
        .map(|(day, d)| {
            let start = service_origin(day) + i64::from(d.arrives / 15) * BLOCK_SECONDS;
            let measure = Measure {
                stop: d.stop,
                route: d.route,
                minute: d.arrives,
                delay: Some(120),
                main: false,
            };
            (start, Quarter { steps: 1, measures: vec![measure], ..<_>::default() })
        })
        .collect();
    stats.write(&list).unwrap();
    let (_, sample, report) = ask();
    assert_eq!(sample, list.len() as u64);
    assert_eq!(report.usual_delay, Some(120));
    assert_eq!(report.departure_date, Some(format_day(usual)));
}
