//! Every figure against a direct computation from the list of measures.

use crate::modules::statistics::cell::DELAY_STEP;
use crate::modules::statistics::commute::Commute;
use crate::modules::statistics::model::Crowding;
use crate::modules::statistics::model::{Answer, RouteDelay};
use crate::modules::statistics::report::{Question, answer, published, zone_report};
use crate::modules::statistics::*;

mod damage;
mod pieces;
use std::fs;

use crate::core::time::{Day, format_day, local_day, months_before, parse_iso_date};
use crate::core::time::{iso_weekday, local_hour, local_time_on, service_origin};
use crate::modules::history::model::STEP_SECONDS;
use crate::modules::history::model::{Passage, Passages};
use crate::modules::statistics::day::BLOCK_SECONDS;
use crate::modules::statistics::model::is_on_time;
use crate::modules::statistics::model::{Measure, Quarter};
use crate::modules::statistics::service::{HOURLY, MONTHLY};
use crate::testing::{DAY, line_timetable};

struct Random(u64);

impl Random {
    fn below(&mut self, limit: i64) -> i64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(11);
        ((self.0 >> 33) % limit as u64) as i64
    }
}

const HOUR: i64 = 3_600;

/// Three weeks of random quarters, some of them missing.
fn quarters(seed: u64, from: i64, to: i64) -> Vec<(i64, Quarter)> {
    let mut random = Random(seed);
    let mut list = Vec::new();
    for start in (from..to).step_by(BLOCK_SECONDS as usize) {
        if random.below(6) == 0 {
            continue;
        }
        let mut quarter = Quarter { steps: (1 << (1 + random.below(30))) - 1, ..<_>::default() };
        for _ in 0..random.below(6) {
            quarter.measures.push(Measure {
                stop: format!("tec:S{}", random.below(5)),
                route: format!("tec:R{}", random.below(3)),
                minute: crate::core::time::local_minutes(start + random.below(900)),
                delay: (random.below(9) > 0).then(|| (random.below(900) - 200) as i32),
                main: random.below(3) == 0,
            });
        }
        if random.below(5) == 0 {
            quarter.crowding.insert(
                format!("tec:R{}", random.below(3)),
                [0; 3].map(|_| random.below(3) as u32),
            );
        }
        list.push((start, quarter));
    }
    list
}

/// Nearest rank, on a plain list.
fn plain_quantile(mut list: Vec<i32>, percent: usize) -> Option<i32> {
    list.sort_unstable();
    let enough = |i: &usize| (i + 1) * 100 >= list.len() * percent;
    let needed = if percent == 90 { 10 } else { 5 };
    (list.len() >= needed).then(|| list[(0..list.len()).find(enough).unwrap()])
}

fn plain_share(list: &[i32]) -> Option<f64> {
    let on_time = list.iter().filter(|d| is_on_time(**d)).count();
    (list.len() >= 5).then(|| on_time as f64 / list.len() as f64)
}

#[track_caller]
fn close(a: Option<i32>, b: Option<i32>) {
    assert_eq!(a.is_some(), b.is_some(), "{a:?} {b:?}");
    let far = (a.unwrap_or(0) - b.unwrap_or(0)).abs();
    assert!(far <= DELAY_STEP / 2, "{a:?} {b:?}");
}

#[test]
fn answers_match_a_direct_computation() {
    let dir = tempfile::tempdir().unwrap();
    // Around the change of the clocks, on 2026-10-25.
    let day = parse_iso_date("2026-10-15").unwrap();
    let (from, now) = (local_time_on(day, 0), local_time_on(day + 20, 0) + 11 * HOUR + 7 * 60);
    let list = quarters(4, from - 30 * HOUR, now - BLOCK_SECONDS);
    let stats = Stats::open(dir.path(), from).unwrap();
    stats.write(&list).unwrap();
    // Again, in another order, one by one: nothing changes.
    let hourly = || fs::read(stats.path(HOURLY, day + 3)).unwrap();
    let before = hourly();
    for quarter in list.iter().rev().filter(|(s, _)| local_day(*s) == day + 3) {
        stats.write(std::slice::from_ref(quarter)).unwrap();
    }
    assert!(before == hourly(), "the same bytes");

    let seen: Vec<&(i64, Quarter)> = list.iter().filter(|(s, _)| *s >= from).collect();
    let steps: u32 = seen.iter().map(|(_, q)| q.steps.count_ones()).sum();
    let all = || seen.iter().flat_map(|(s, q)| q.measures.iter().map(move |m| (*s, m)));
    let delays = |keep: &dyn Fn(i64, &Measure) -> bool| -> Vec<i32> {
        all().filter(|(s, m)| keep(*s, m)).filter_map(|(_, m)| m.delay).collect()
    };
    let questions = [
        Question::RoutePunctuality { route: "tec:R1".into() },
        Question::RouteByHour { route: "tec:R1".into() },
        Question::StopReliability { stops: vec!["tec:S1".into(), "tec:S3".into()] },
        Question::CrowdingByHour { route: "tec:R2".into() },
        Question::Cancellations {
            routes: vec!["tec:R2".into(), "tec:none".into(), "tec:R0".into()],
        },
    ];
    let (coverage, answers) = answer(&stats, &questions, day, now, || false).unwrap();
    assert_eq!((coverage.from, coverage.to), (from, now));
    let share = f64::from(steps) / ((now - from) / 30 + 1) as f64;
    assert!((coverage.observed_share - share).abs() < 0.001, "{coverage:?} {share}");

    let mut answers = answers.into_iter();
    let (sample, Answer::RoutePunctuality { on_time_share, network_on_time_share, days }) =
        answers.next().unwrap()
    else {
        panic!()
    };
    let r1 = delays(&|_, m| m.route == "tec:R1" && m.main);
    assert_eq!((sample, on_time_share), (r1.len() as u64, plain_share(&r1)));
    assert_eq!(network_on_time_share, plain_share(&delays(&|_, m| m.main)));
    assert_eq!(days.len(), 21);
    for (row, day) in days.iter().zip(day..) {
        let own = delays(&|s, m| local_day(s) == day && m.route == "tec:R1" && m.main);
        assert_eq!((&row.date, row.passages), (&format_day(day), own.len() as u64));
        assert_eq!(row.on_time_share, plain_share(&own));
        let network = delays(&|s, m| local_day(s) == day && m.main);
        assert_eq!(row.network_on_time_share, plain_share(&network));
        let steps: u32 =
            seen.iter().filter(|(s, _)| local_day(*s) == day).map(|q| q.1.steps.count_ones()).sum();
        let length = (local_time_on(day + 1, 0).min(now) - local_time_on(day, 0)) / 30;
        assert!((row.observed_share - f64::from(steps) / length as f64).abs() < 0.002, "{row:?}");
    }

    let (_, Answer::RouteByHour { hours }) = answers.next().unwrap() else { panic!() };
    assert_eq!(hours.len(), 24);
    for row in &hours {
        let own = delays(&|s, m| local_hour(s) == row.hour && m.route == "tec:R1" && m.main);
        assert_eq!(row.passages, own.len() as u64);
        close(row.median_delay, plain_quantile(own.clone(), 50));
        close(row.p90_delay, plain_quantile(own, 90));
    }

    let (sample, Answer::StopReliability { median_delay, p90_delay, on_time_share, routes }) =
        answers.next().unwrap()
    else {
        panic!()
    };
    let at = |m: &Measure| m.stop == "tec:S1" || m.stop == "tec:S3";
    let own = delays(&|_, m| at(m));
    assert_eq!((sample, on_time_share), (own.len() as u64, plain_share(&own)));
    close(median_delay, plain_quantile(own.clone(), 50));
    close(p90_delay, plain_quantile(own, 90));
    assert!(routes.len() == 3 && routes.is_sorted_by_key(|r| std::cmp::Reverse(r.passages)));
    for RouteDelay { route_id, passages, median_delay, p90_delay, on_time_share } in routes {
        let own = delays(&|_, m| at(m) && m.route == route_id);
        assert_eq!((passages, on_time_share), (own.len() as u64, plain_share(&own)));
        close(median_delay, plain_quantile(own.clone(), 50));
        close(p90_delay, plain_quantile(own, 90));
    }

    let (sample, Answer::CrowdingByHour { hours }) = answers.next().unwrap() else { panic!() };
    let mut total = 0;
    for row in hours {
        let mut sum: Crowding = [0; 3];
        for (_, quarter) in seen.iter().filter(|(s, _)| local_hour(*s) == row.hour) {
            for (a, b) in sum.iter_mut().zip(quarter.crowding.get("tec:R2").unwrap_or(&[0; 3])) {
                *a += b;
            }
        }
        assert_eq!([row.seats, row.standing, row.full], sum);
        assert_eq!(row.reports, sum.iter().sum::<u32>());
        total += u64::from(row.reports);
    }
    assert!(total > 0 && sample == total);

    let (sample, Answer::Cancellations(list)) = answers.next().unwrap() else { panic!() };
    let main = |id: &'static str| all().filter(move |(_, m)| m.main && m.route == id);
    let gone = |id| main(id).filter(|(_, m)| m.delay.is_none()).count() as u32;
    assert_eq!(list, [gone("tec:R2"), 0, gone("tec:R0")]);
    assert_eq!(sample as usize, main("tec:R2").count() + main("tec:R0").count());
}

#[test]
fn zone_figures_match_a_direct_computation() {
    let mut random = Random(8);
    let from = local_time_on(DAY - 9, 0) + 5 * HOUR;
    let to = from + 9 * 86_400;
    let mut found = Passages { routes: vec!["a".into(), "".into(), "b".into()], ..<_>::default() };
    let first = from - from.rem_euclid(BLOCK_SECONDS);
    // One night is missing, and a whole day.
    let missing = |t: i64| (local_hour(t) == 3) || local_day(t) == DAY - 5;
    for block in (first..to).step_by(BLOCK_SECONDS as usize).filter(|t| !missing(*t)) {
        found.recorded.push((block, (1 << 30) - 1));
        for _ in 0..random.below(3) {
            found.list.push(Passage {
                time: block + random.below(900),
                route: random.below(3) as u32,
                delay: (random.below(7) > 0).then(|| (random.below(12) - 2) as i16),
            });
        }
    }
    let report = zone_report(&found, from, to);
    let of = |keep: &dyn Fn(&Passage) -> bool| {
        let kept: Vec<&Passage> = found.list.iter().filter(|p| keep(p)).collect();
        let delays: Vec<i32> = kept.iter().filter_map(|p| Some(i32::from(p.delay?) * 60)).collect();
        (published(kept.len() as u64), delays)
    };
    assert_eq!(
        [4, 5, 7, 8, 12, 13].map(published),
        [None, Some(5), Some(5), Some(10), Some(10), Some(15)]
    );
    assert_eq!(report.passages, published(found.list.len() as u64));
    assert_eq!(report.median_delay, plain_quantile(of(&|_| true).1, 50));
    assert_eq!(report.hours.len(), 23, "03:00 was never recorded");
    for row in &report.hours {
        let (count, delays) = of(&|p| local_hour(p.time) == row.hour);
        assert_eq!((row.count, row.median_delay), (count, plain_quantile(delays, 50)));
    }
    assert_eq!(report.days.len(), 9);
    for row in &report.days {
        let (count, delays) = of(&|p| format_day(local_day(p.time)) == row.date);
        assert_eq!((row.passages, row.median_delay), (count, plain_quantile(delays, 50)));
    }
    assert_eq!(report.days[1].observed_share, 0.958, "23 hours of 24");
    assert_eq!(report.routes.len(), 2, "vehicles without a route are only in the total");
    for row in &report.routes {
        let index = found.routes.iter().position(|r| *r == row.route_id).unwrap() as u32;
        let (count, delays) = of(&|p| p.route == index);
        let share = plain_share(&delays).map(|s| (s * 20.0).round() / 20.0);
        assert_eq!((Some(row.passages), row.on_time_share), (count, share));
        assert_eq!(row.median_delay, plain_quantile(delays.clone(), 50));
        assert_eq!(row.p90_delay, plain_quantile(delays, 90));
    }
    let steps = found.recorded.len() as f64 * 30.0;
    assert!((report.coverage.observed_share - steps / ((to - from) / 30) as f64).abs() < 0.001);
}

#[test]
fn a_quarter_survives_a_restart_and_is_counted_once() {
    let dir = tempfile::tempdir().unwrap();
    let noon = local_time_on(DAY, 12);
    let measure = |delay| Measure {
        stop: "tec:S".into(),
        route: "tec:R".into(),
        minute: 720,
        delay: Some(delay),
        main: true,
    };
    let stats = Stats::open(dir.path(), noon).unwrap();
    stats.tick(noon, true).unwrap();
    stats.tick(noon + 30, false).unwrap();
    // Delays next to the limits of "on time" stay on their side.
    stats.observe(noon + 1, [-60, -59, 179, 180].map(measure).to_vec());
    stats.crowding(noon + 1, "tec:R", 3);
    stats.crowding(noon + 1, "tec:R", 9);
    stats.flush().unwrap();
    stats.flush().unwrap();
    drop(stats);
    let stats = Stats::open(dir.path(), noon + 60).unwrap();
    stats.observe(noon + 61, vec![measure(0)]);
    stats.tick(noon + 61, true).unwrap();
    stats.tick(noon + BLOCK_SECONDS, true).unwrap();
    let hours = stats.hours(DAY).unwrap();
    assert_eq!(hours.steps[12], 2);
    let (cell, reports) = &hours.route("tec:R").unwrap()[&12];
    assert_eq!((cell.count(), cell.on_time, *reports), (5, 3, [0, 0, 1]));
    assert!(hours.route("tec:other").unwrap().is_empty());
}

#[test]
fn retention() {
    let dir = tempfile::tempdir().unwrap();
    let stats = Stats::open(dir.path(), 0).unwrap();
    let days = [DAY, DAY - 30, DAY - 31, months_before(DAY, 25), months_before(DAY, 25) - 1];
    let quarter = |day| (local_time_on(day, 12), Quarter { steps: 1, ..Quarter::default() });
    stats.write(&days.map(quarter)).unwrap();
    stats.purge(DAY, 30).unwrap();
    assert_eq!(days.map(|d| stats.hours(d).is_some()), [true, true, true, true, false]);
    let detail = days.map(|d| stats.stop_times(d, &[]).is_some());
    assert_eq!(detail, [true, true, false, false, false]);
}

/// The advice of the commute, from its definition: the last departure for which
/// at least 9 of 10 measured days arrived in time, out of 10 days or more.
#[test]
fn a_commute_gets_the_last_departure_that_is_reliable() {
    let t = line_timetable();
    let commute = Commute {
        from: vec!["tec:A".into()],
        to: vec!["tec:D".into()],
        routes: vec![],
        days: 0b0001_1111,
        earliest: 7 * 60,
        latest: 9 * 60,
    };
    let departures: Vec<_> = commute.departures(&t, DAY).into_iter().collect();
    // By hand, from the timetable.
    let mut expected = Vec::new();
    for trip in 0..t.trips.len() as u32 {
        let p = t.pattern_of(trip);
        let at = |id: &str| {
            (0..p.stop_count).find(|i| t.text(t.stops[t.stop_at(p, *i) as usize].id) == id)
        };
        if let (Some(a), Some(d)) = (at("tec:A"), at("tec:D"))
            && a < d
            && t.trip_runs_on(trip, DAY)
            && t.departure(trip, a) >= 7 * 3_600
            && t.departure(trip, d) <= 9 * 3_600
        {
            expected.push(((t.departure(trip, a) / 60) as u16, (t.departure(trip, d) / 60) as u16));
        }
    }
    expected.sort_unstable();
    expected.dedup();
    assert!(!expected.is_empty());
    let pairs: Vec<_> = departures.iter().map(|d| (d.leaves, d.arrives)).collect();
    assert_eq!(pairs, expected);

    let last = departures.last().unwrap().clone();
    let limit = last.arrives + 5;
    let commute = Commute { latest: limit, ..commute };
    let now = service_origin(DAY) + 7 * HOUR;
    let ask = |late: usize, cancelled: usize, days: usize| {
        let dir = tempfile::tempdir().unwrap();
        let stats = Stats::open(dir.path(), now).unwrap();
        let weekdays = (DAY - 29..=DAY).rev().filter(|d| iso_weekday(*d) <= 5).take(days);
        let mut list: Vec<(i64, Quarter)> = Vec::new();
        for (i, day) in weekdays.enumerate() {
            let delay = match i {
                i if i < late => Some(330),
                i if i < late + cancelled => None,
                _ => Some(300),
            };
            let measure = |minute| Measure {
                stop: last.stop.clone(),
                route: last.route.clone(),
                minute,
                delay,
                main: false,
            };
            let start = service_origin(day) + i64::from(last.arrives / 15) * BLOCK_SECONDS;
            // Another bus of the line, outside of the window, is always late.
            let measures = vec![measure(last.arrives), measure(1_200)];
            list.push((start, Quarter { steps: 1, measures, ..<_>::default() }));
        }
        // Weekends do not count.
        let sunday = (DAY - 7..DAY).find(|d| iso_weekday(*d) == 7).unwrap();
        let mut other = list[0].1.clone();
        other.measures[0].delay = Some(3_000);
        list.push((service_origin(sunday) + 8 * HOUR, other));
        stats.write(&list).unwrap();
        commute.report(&stats, &t, now, 30)
    };
    let leaves = format!("{:02}:{:02}", last.leaves / 60, last.leaves % 60);
    let (coverage, sample, report) = ask(1, 1, 20);
    assert_eq!(sample, 20);
    assert_eq!(report.departure_for_90.as_ref(), Some(&leaves), "18 of 20");
    assert_eq!((report.departure_sample, report.departure_on_time_share), (Some(20), Some(0.9)));
    assert_eq!((report.usual_delay, report.cancelled_share), (Some(300), Some(0.05)));
    assert_eq!(report.departure_date, Some(format_day(DAY)));
    assert_eq!(coverage.from, local_time_on(DAY - 29, 0));
    assert_eq!(ask(2, 1, 20).2.departure_for_90, None, "17 of 20");
    let few = ask(0, 0, 9);
    assert_eq!((few.1, few.2.departure_for_90), (9, None), "nine days prove nothing");
    assert_eq!(ask(0, 0, 10).2.departure_for_90, Some(leaves));
}

/// The share of a day only counts the part of it that was asked for.
#[test]
fn a_period_can_start_and_end_in_the_middle_of_a_day() {
    let (from, to) = (local_time_on(DAY - 2, 18), local_time_on(DAY, 9) + 600);
    let shares = |missing: &dyn Fn(i64) -> bool| -> Vec<f64> {
        let mut found = Passages::default();
        for block in (from..=to).step_by(BLOCK_SECONDS as usize).filter(|b| !missing(*b)) {
            let inside = |step: &i64| block + step * STEP_SECONDS <= to;
            let mask = (0..30).filter(inside).fold(0, |mask, step| mask | 1 << step);
            found.recorded.push((block, mask));
        }
        zone_report(&found, from, to).days.iter().map(|d| d.observed_share).collect()
    };
    assert_eq!(shares(&|_| false), [1.0, 1.0, 1.0], "six hours, a day, nine hours");
    // Three of the six hours of the first evening.
    assert_eq!(shares(&|t| t < from + 3 * HOUR), [0.5, 1.0, 1.0]);
}

/// Once the last useful bus has gone, the advice is about the next day.
#[test]
fn a_commute_looks_ahead_when_its_window_is_over() {
    let t = line_timetable();
    let dir = tempfile::tempdir().unwrap();
    let stats = Stats::open(dir.path(), service_origin(DAY)).unwrap();
    let commute = Commute {
        from: vec!["tec:A".into()],
        to: vec!["tec:D".into()],
        routes: vec![],
        days: 0b0111_1111,
        earliest: 7 * 60,
        latest: 9 * 60,
    };
    let last = i64::from(commute.departures(&t, DAY).last().unwrap().leaves) * 60;
    let on = |second: i64| {
        let now = local_time_on(DAY, 0) + second;
        commute.report(&stats, &t, now, 30).2.departure_date
    };
    assert_eq!(on(6 * HOUR), Some(format_day(DAY)));
    assert_eq!(on(last), Some(format_day(DAY)), "the last one can still be taken");
    let next = (DAY + 1..DAY + 14).find(|d| !commute.departures(&t, *d).is_empty()).unwrap();
    assert_eq!(on(last + 60), Some(format_day(next)));
    assert_eq!(on(20 * HOUR), Some(format_day(next)));
}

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

/// Months added up give the same answers as their days, but for what is erased.
#[test]
fn old_months_answer_like_their_days() {
    let dir = tempfile::tempdir().unwrap();
    let day = |text| parse_iso_date(text).unwrap();
    let (first, today) = (day("2026-07-01"), day("2026-12-10"));
    let list = quarters(11, local_time_on(first, 0), local_time_on(today, 9));
    let stats = Stats::open(dir.path(), 0).unwrap();
    stats.write(&list).unwrap();
    let questions = [
        Question::RoutePunctuality { route: "tec:R1".into() },
        Question::RouteByHour { route: "tec:R1".into() },
        Question::StopReliability { stops: vec!["tec:S1".into(), "tec:S3".into()] },
        Question::CrowdingByHour { route: "tec:R2".into() },
        Question::Cancellations { routes: vec!["tec:R2".into()] },
    ];
    let now = local_time_on(today, 10);
    let ask = || answer(&stats, &questions, first, now, || false).unwrap();
    let before = ask();
    stats.purge(today, 30).unwrap();
    // Interrupted after the month was written, then done again.
    let october = stats.path(MONTHLY, day("2026-10-01"));
    let bytes = fs::read(&october).unwrap();
    stats.purge(today, 30).unwrap();
    assert!(fs::read(&october).unwrap() == bytes);
    assert!(stats.month(day("2026-11-01")).is_none(), "its details are still there");
    let after = ask();
    assert_eq!(before.0, after.0, "the same coverage");
    for ((sample, answer), (kept, reduced)) in before.1.iter().zip(&after.1) {
        // With some passages a day, few counters are small.
        assert!(*kept <= *sample && *kept * 10 >= *sample * 7, "{kept} of {sample}");
        if let (Answer::RouteByHour { hours: a }, Answer::RouteByHour { hours: b }) =
            (answer, reduced)
        {
            assert_eq!(a.len(), b.len());
            let near = |a: &Option<i32>, b: &Option<i32>| (a.unwrap() - b.unwrap()).abs() <= 90;
            assert!(a.iter().zip(b).all(|(a, b)| near(&a.median_delay, &b.median_delay)));
        }
        if let (
            Answer::RoutePunctuality { days: a, .. },
            Answer::RoutePunctuality { days: b, .. },
        ) = (answer, reduced)
        {
            for (a, b) in a.iter().zip(b) {
                let same = a.passages < 5 && b.passages == 0;
                assert!(a == b || same && a.observed_share == b.observed_share, "{a:?} {b:?}");
            }
        }
    }
    // Nothing small is left, in any file.
    let ids: Vec<String> = (0..5).map(|i| format!("tec:S{i}")).collect();
    let october = stats.month(day("2026-10-01")).unwrap();
    let stops = october.stops(&ids).unwrap();
    assert!(!stops.is_empty());
    assert!(stops.iter().flat_map(|(_, _, cells)| cells.values()).all(|c| c.count() >= 5));
    let old = stats.hours(day("2026-10-15")).unwrap();
    assert!(old.stops(&ids).unwrap().is_empty());
}
