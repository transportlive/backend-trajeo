use std::sync::atomic::AtomicBool;

use super::super::cell::{CLASSES, Cell, Tally, class_of, is_revealing, protect, protect_hours};
use super::super::day::steps_in;
use super::super::directory::Directory;
use super::super::model::{DayFilter, Period, Scope, Span};
use super::super::report::{Subject, Sums};
use super::*;
use crate::core::time::{local_day, local_hour, month_start};
use crate::modules::statistics::model::is_on_time;

fn sums(stats: &NetworkStatistics, subject: Subject, scope: &Scope, text: &str) -> Sums {
    let period = Period::parse(text).unwrap();
    stats.sums(subject, scope, period.span(), &period.parts(), &AtomicBool::new(false)).unwrap()
}

/// Nearest rank, on the sorted list.
fn plain_quantile(list: &[i32], percent: usize) -> Option<i32> {
    let mut list = list.to_vec();
    list.sort_unstable();
    let needed = if percent == 90 { 10 } else { 5 };
    let rank = (list.len() * percent).div_ceil(100).max(1);
    (list.len() >= needed).then(|| list[rank - 1])
}

fn cell_of(delays: &[Option<i32>]) -> Cell {
    let mut cell = Cell::default();
    delays.iter().for_each(|delay| cell.add(delay.map(class_of), 1));
    cell
}

#[test]
fn merged_cells_equal_one_cell_and_quantiles_are_close() {
    let mut random = Random(5);
    for size in [5, 9, 10, 57, 2_000] {
        let list: Vec<i32> =
            (0..size).map(|_| random.below(random_limit(size)) as i32 - 400).collect();
        let whole = cell_of(&list.iter().map(|d| Some(*d)).collect::<Vec<_>>());
        let mut merged = Cell::default();
        for part in list.chunks(7) {
            merged.merge(&cell_of(&part.iter().map(|d| Some(*d)).collect::<Vec<_>>()));
        }
        assert_eq!(merged, whole);
        for percent in [50, 90] {
            let (found, exact) = (merged.quantile(percent as u64), plain_quantile(&list, percent));
            assert_eq!(found.is_some(), exact.is_some());
            let (Some(found), Some(exact)) = (found, exact) else { continue };
            // The same class; half its width at most.
            assert_eq!(class_of(found), class_of(exact));
            let width = if (-120..300).contains(&exact) { 16 } else { 151 };
            assert!((found - exact).abs() <= width, "{found} for {exact}");
        }
        let on_time = list.iter().filter(|d| is_on_time(**d)).count() as u64;
        assert_eq!(merged.on_time(), on_time, "exact, not rounded to a class");
    }
}

fn random_limit(size: usize) -> i64 {
    if size > 100 { 2_100 } else { 900 }
}

#[test]
fn a_mean_of_medians_would_be_wrong() {
    let quiet = cell_of(&[Some(0); 5]);
    let busy = cell_of(&[Some(600); 95]);
    let mut both = quiet.clone();
    both.merge(&busy);
    assert_eq!(both.quantile(50), Some(630));
}

/// From the events to the answers, over a change of year and of the clocks,
/// against sums made by hand from the same events.
#[test]
fn answers_match_a_direct_computation() {
    for (from, to, periods) in [
        ("2026-11-20", "2027-01-20", vec!["2026-12-31", "2026-W53", "2026-12", "2026", "2027"]),
        ("2027-03-20", "2027-04-10", vec!["2027-03-28", "2027-W12", "2027-03", "2027-04"]),
        ("2027-10-25", "2027-11-08", vec!["2027-10-31", "2027-W43", "2027-10"]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let events = events(9, day(from), day(to));
        let stats = fill(dir.path(), &events);
        let scopes = [
            Scope::default(),
            Scope { carrier: Some("red".into()), ..Scope::default() },
            Scope { carrier: Some("red".into()), kind: Some("bus".into()), ..Scope::default() },
            Scope { days: DayFilter::Working, ..Scope::default() },
        ];
        for text in periods {
            let span = Period::parse(text).unwrap().span();
            for scope in &scopes {
                check_network(&stats, &events, scope, text, span);
            }
            for number in 0..4 {
                check_line(&stats, &events, number, text, span);
            }
        }
    }
}

fn check_network(
    stats: &NetworkStatistics,
    events: &[Event],
    scope: &Scope,
    text: &str,
    span: Span,
) {
    let lines = lines();
    let is_wanted = |id: &str| {
        lines.iter().any(|l| {
            l.id == id
                && scope.carrier.as_ref().is_none_or(|c| *c == l.carrier)
                && scope.kind.as_ref().is_none_or(|k| *k == l.kind)
        })
    };
    let wanted: Vec<(i64, Option<i32>)> = events
        .iter()
        .filter(|(now, ..)| {
            let day = local_day(*now);
            (span.from..=span.to).contains(&day) && scope.days.keeps(day)
        })
        .flat_map(|(now, _, trips)| trips.iter().map(move |t| (*now, t)))
        .filter(|(_, t)| is_wanted(&t.route))
        .map(|(now, t)| (now, t.delay))
        .collect();
    let direct = cell_of(&wanted.iter().map(|(_, d)| *d).collect::<Vec<_>>());
    let found = sums(stats, Subject::Network, scope, text);
    assert_eq!(found.total.cell, direct, "{text} {scope:?}");
    let parts = found.parts.iter().fold(Cell::default(), |mut sum, part| {
        sum.merge(&part.cell);
        sum
    });
    if !found.parts.is_empty() {
        assert_eq!(parts, direct, "the parts make the whole");
    }
    // Hours only lack what was too small in one day.
    for (hour, cell) in found.hours.iter().enumerate() {
        let direct =
            wanted.iter().filter(|(now, d)| usize::from(local_hour(*now)) == hour && d.is_some());
        assert!(cell.measured() <= direct.count() as u64);
    }
}

fn check_line(stats: &NetworkStatistics, events: &[Event], number: u32, text: &str, span: Span) {
    let id = &lines()[number as usize].id;
    let last = local_day(events[events.len() - 1].0);
    let trips = |day: Day| -> Vec<Option<i32>> {
        let of_day = events.iter().filter(|(now, ..)| local_day(*now) == day);
        of_day.flat_map(|(_, _, t)| t).filter(|t| t.route == *id).map(|t| t.delay).collect()
    };
    let mut direct = Cell::default();
    for day in span.from..=span.to {
        let mut cell = cell_of(&trips(day));
        // A whole month that is over also gives the small days, without a date.
        let month = Period::of(super::super::model::Unit::Month, day).span();
        let is_closed = month.to < local_day(events[events.len() - 1].0 + 900);
        let is_whole = is_closed && span.from <= month.from && month.to <= span.to;
        if !is_whole {
            let measured = cell.measured();
            if is_revealing(measured) {
                cell = Cell::default();
            } else if is_revealing(cell.cancelled.into()) {
                cell.cancelled = 0;
            }
        }
        direct.merge(&cell);
    }
    let found = sums(stats, Subject::Line(number), &Scope::default(), text).total.cell;
    let is_closed = month_start(span.from) < month_start(last);
    if span.from == span.to && is_closed {
        // Closing a month can move one more day into the rest.
        assert!(found == direct || found.is_empty(), "{text} {id}");
    } else if span.to - span.from == 6 && is_closed {
        assert!(found.measured() <= direct.measured(), "{text} {id}");
    } else {
        assert_eq!(found, direct, "{text} {id}");
    }
}

#[test]
fn a_change_of_the_clocks_is_a_whole_day() {
    assert_eq!((steps_in(day("2027-03-28")), steps_in(day("2027-10-31"))), (276, 300));
    for (from, to, changing) in
        [("2027-03-27", "2027-03-29", "2027-03-28"), ("2027-10-30", "2027-11-01", "2027-10-31")]
    {
        let dir = tempfile::tempdir().unwrap();
        let stats = fill(dir.path(), &events(3, day(from), day(to)));
        for text in [from, changing, to] {
            let found = sums(&stats, Subject::Network, &Scope::default(), text).total;
            assert!((found.coverage - 1.0).abs() < 1e-9, "{text}: {}", found.coverage);
            assert_eq!((found.days, found.carriers.len()), (1, 2));
        }
    }
}

#[test]
fn holes_are_told() {
    let dir = tempfile::tempdir().unwrap();
    let mut events = events(4, day("2027-02-01"), day("2027-02-10"));
    // Nothing for two days, and one carrier is silent until noon on another.
    let noon = local_time_on(day("2027-02-08"), 12);
    events.retain(|(now, carrier, _)| {
        !(day("2027-02-03")..=day("2027-02-04")).contains(&local_day(*now))
            && !(local_day(*now) == day("2027-02-08") && *now < noon && *carrier == "blue")
    });
    let stats = fill(dir.path(), &events);
    let found = sums(&stats, Subject::Network, &Scope::default(), "2027-02");
    let part = |at: usize| (found.parts[at].days, (found.parts[at].coverage * 100.0).round());
    assert_eq!((part(1), part(2), part(3), part(7)), ((1, 100.0), (0, 0.0), (0, 0.0), (1, 75.0)));
    assert_eq!((found.total.days, found.total.working_days), (8, 6));
    assert_eq!(part(20), (0, 0.0), "the future");
    let blue = Scope { carrier: Some("blue".into()), ..Scope::default() };
    let blue = sums(&stats, Subject::Network, &blue, "2027-02-08").total;
    assert_eq!((blue.coverage, blue.carriers), (0.5, vec!["blue".to_owned()]));
}

/// Whatever the figures, nothing under five trips stays in the files, not even as
/// the difference between a total and its parts.
#[test]
fn nothing_small_is_kept() {
    let mut random = Random(77);
    for _ in 0..3_000 {
        let most = 1 + random.below(12);
        let mut cells: Vec<Cell> = Vec::new();
        for _ in 0..random.below(31) {
            let trips = random.below(most);
            let mut cell = Cell { cancelled: random.below(3) as u32, ..Cell::default() };
            (0..trips).for_each(|_| cell.add(Some(random.below(CLASSES as i64) as u8), 1));
            cells.push(cell);
        }
        let all = |cells: &[Cell], rest: &Cell| {
            cells.iter().map(Cell::measured).sum::<u64>() + rest.measured()
        };
        let (mut rest, before) = (Cell::default(), all(&cells, &Cell::default()));
        protect(&mut cells, &mut rest);
        assert!(!is_revealing(rest.measured()));
        assert!(!cells.iter().any(|c| is_revealing(c.measured())));
        assert!(!cells.iter().any(|c| is_revealing(c.cancelled.into())));
        let after = all(&cells, &rest);
        assert_eq!(after, if is_revealing(before) { 0 } else { before });

        let mut hours: [Tally; 24] = std::array::from_fn(|_| [random.below(most) as u32, 0]);
        let sum = |hours: &[Tally; 24]| hours.iter().map(|h| u64::from(h[0])).sum::<u64>();
        let before = sum(&hours);
        protect_hours(&mut hours);
        assert!(!hours.iter().any(|h| is_revealing(h[0].into())));
        assert!(!is_revealing(before - sum(&hours)) || before < 5);
    }
}

#[test]
fn small_days_of_a_line_only_show_in_a_month_that_is_over() {
    let dir = tempfile::tempdir().unwrap();
    let first = day("2027-05-01");
    let stats = open(dir.path(), local_time_on(first, 0));
    let line = Subject::Line(2);
    let trips = |text: &str| sums(&stats, line, &Scope::default(), text).total.cell.measured();
    for day in first..first + 31 {
        let noon = local_time_on(day, 12);
        stats.count(noon, noon, "red", &[trip("red:3", Some(60)), trip("red:3", Some(900))]);
        stats.flush(local_time_on(day + 1, 1)).unwrap();
        if day == first + 20 {
            assert_eq!((trips("2027-05-10"), trips("2027-05")), (0, 0));
        }
    }
    assert_eq!((trips("2027-05-10"), trips("2027-W19"), trips("2027-05")), (0, 0, 62));
    assert_eq!(trips("2027"), 62);
    let year = sums(&stats, line, &Scope::default(), "2027");
    assert_eq!(year.parts[4].cell.measured(), 62, "the month is known, not its days");
    let hours = year.line_hours.unwrap();
    assert_eq!((hours[12], hours[13]), ([62, 31], [0, 0]));
    let working = Scope { days: DayFilter::Working, ..Scope::default() };
    assert!(sums(&stats, line, &working, "2027-05").total.cell.is_empty());
}

#[test]
fn lines_keep_their_number() {
    let mut directory = Directory::default();
    let old = [
        info("red:H1-100", "bus", "1", "Gare - Parc"),
        info("red:N1-100", "bus", "1", "Port - Parc"),
        info("red:77", "bus", "9", "Nord - Sud"),
        info("red:78", "bus", "8", "Est - Ouest"),
        info("red:79", "bus", "8", "Est - Ouest"),
        info("blue:5", "train", "IC", "Nord -- Sud"),
    ];
    directory.update("v1", &old);
    // Another carrier has no timetable today: it loses nothing.
    let new = [
        info("red:N1-205", "bus", "1", "Port - Parc - Zoo"),
        info("red:H1-205", "bus", "1", "Gare - Parc"),
        info("red:901", "bus", "9", "Nord - Sud"),
        info("red:902", "bus", "8", "Est - Ouest"),
        info("red:903", "tram", "9", "Nord - Sud"),
        info("red:904", "bus", "1", "Gare - Parc"),
    ];
    directory.update("v2", &new);
    let find = |id: &str| directory.find(id);
    assert_eq!((find("red:H1-205"), find("red:N1-205")), (Some(0), Some(1)), "a new version");
    assert_eq!((find("red:901"), find("red:77")), (Some(2), Some(2)), "both ids lead to it");
    assert_eq!(find("red:902"), Some(6), "two old lines are like it: no guess");
    assert_eq!(find("red:903"), Some(7), "another kind of vehicle");
    assert_eq!(find("red:904"), Some(8), "the number is taken");
    assert_eq!(find("blue:5"), Some(5));
    assert_eq!(directory.line(1).unwrap().long_name, "Port - Parc - Zoo");
    // Back to the first timetable: the old ids come back to their lines.
    directory.update("v1", &old);
    assert_eq!(directory.line(0).unwrap().id(), "red:H1-100");
    let copy = Directory::read(&directory.write()).unwrap();
    assert_eq!((copy.count(), copy.find("red:H1-205"), copy.version()), (9, Some(0), "v1"));
    assert!((0..9).all(|n| copy.line(n) == directory.line(n)));
}
