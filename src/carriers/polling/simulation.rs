//! Whole days of the scheduler against imitated operators, in no time and without
//! a network. The table of docs/architecture.md, section 5, comes from
//! `the_table_of_the_paces`.

use super::super::Registry;
use super::super::model::FeedKind;
use super::budget::Budget;
use super::schedule::Source;
use crate::core::time::local_time_on;

const DAY: f64 = 86_400.0;
/// 24 December 2026.
const TODAY: i32 = 20_811;

/// Publishes every `period` seconds, readable one second later.
#[derive(Clone, Copy)]
struct Operator {
    period: f64,
    /// Nothing new between these times.
    silence: (f64, f64),
}

impl Operator {
    /// Date of what can be read at a time.
    fn stamp(&self, at: f64) -> f64 {
        let at = if (self.silence.0..self.silence.1).contains(&at) { self.silence.0 } else { at };
        // A little irregular, as the true ones.
        let number = ((at - 1.0) / self.period).floor();
        let jitter = |n: f64| (n * 0.618).fract() * 1.2 - 0.6;
        let date = number * self.period + jitter(number);
        if date > at - 1.0 { (number - 1.0) * self.period + jitter(number - 1.0) } else { date }
    }
}

struct Day {
    requests: u32,
    /// Mean age of the TEC positions while somebody looks, and at other times.
    age_watched: f64,
    age_alone: f64,
    /// Longest time between two readings of these positions, awake or not.
    longest: f64,
    /// Share of the watched time with positions younger than a minute.
    live: f64,
    /// Least time between two requests of one feed.
    shortest: f64,
    /// What the apps are told at the end about the pace of the STIB.
    told: Option<f64>,
}

struct Case {
    live: u32,
    limit: u32,
    /// Hours of the day during which somebody looks at everything.
    hours: std::ops::Range<f64>,
    tec: Operator,
    start: f64,
    /// Answers 429 between these times.
    refused: (f64, f64),
}

impl Case {
    fn new(live: u32, limit: u32, hours: std::ops::Range<f64>) -> Self {
        let tec = Operator { period: 15.4, silence: (0.0, 0.0) };
        Self { live, limit, hours, tec, start: midnight(), refused: (0.0, 0.0) }
    }

    fn run(&self) -> Day {
        let dir = tempfile::tempdir().unwrap();
        let budget = Budget::open(dir.path().join("requests"), self.limit, 4, self.start);
        self.run_with(&budget)
    }

    fn run_with(&self, budget: &Budget) -> Day {
        let registry = Registry::enabled(&[]).unwrap();
        let mut sources = Vec::new();
        for carrier in registry.iter() {
            let (id, measured) =
                (carrier.profile().id, carrier.profile().capabilities.measured_positions);
            for spec in carrier.feeds() {
                let is_live = measured && spec.kind == FeedKind::Positions;
                let operator = match (id, is_live) {
                    ("tec", _) => self.tec,
                    (_, true) => Operator { period: 20.0, silence: (0.0, 0.0) },
                    _ => Operator { period: 30.0, silence: (0.0, 0.0) },
                };
                let source = Source::new(*spec, is_live, self.live, None, budget);
                sources.push((source, operator, id == "tec" && is_live, 0.0f64, 0.0f64, 0.0f64));
            }
        }
        let end = midnight() + DAY;
        let is_watched = |t: f64| self.hours.contains(&((t - midnight()) / 3_600.0));
        let (mut requests, mut shown, mut read_at) = (0, 0.0, self.start);
        let (mut watched, mut alone) = ((0.0, 0u32, 0u32), (0.0, 0u32));
        let (mut longest, mut shortest) = (0.0f64, f64::MAX);
        let mut archive = self.start;
        let mut now = self.start;
        while now < end {
            if now >= archive {
                requests += (0..4).filter(|_| budget.take_archive(now)).count() as u32;
                archive += budget.archive_period();
            }
            for (source, operator, is_tec, seen, asked, due) in &mut sources {
                // As the poller: the plan is made again every 30 seconds at least.
                if *due > now {
                    continue;
                }
                let at = source.due(budget, is_watched(now), now);
                if at > now || !source.asked(budget, now) {
                    *due = at.min(now + 30.0);
                    continue;
                }
                requests += 1;
                shortest = shortest.min(now - *asked);
                *asked = now;
                if (self.refused.0..self.refused.1).contains(&now) {
                    source.failed(now, 60.0);
                    continue;
                }
                let stamp = operator.stamp(now);
                if stamp > *seen {
                    *seen = stamp;
                    source.found(now, source.spec.dated.then_some(stamp));
                } else {
                    source.missed(now);
                }
                if *is_tec {
                    longest = longest.max(now - read_at);
                    (shown, read_at) = (stamp, now);
                }
            }
            let age = now - shown;
            if is_watched(now) {
                let is_live = age < 60.0;
                watched.1 += 1;
                if is_live {
                    watched.0 += age;
                    watched.2 += 1;
                }
            } else if shown > 0.0 {
                alone.0 += age;
                alone.1 += 1;
            }
            now += 0.5;
        }
        let stib = sources.iter().find(|s| !s.0.spec.dated && s.0.spec.kind == FeedKind::Positions);
        let told = stib.and_then(|s| s.0.interval(budget, now - 1.0));
        Day {
            requests,
            age_watched: watched.0 / f64::from(watched.2.max(1)),
            age_alone: alone.0 / f64::from(alone.1.max(1)),
            live: f64::from(watched.2) / f64::from(watched.1.max(1)),
            longest,
            shortest,
            told,
        }
    }
}

fn midnight() -> f64 {
    local_time_on(TODAY, 0) as f64
}

#[test]
#[ignore = "prints the table of the documentation"]
fn the_table_of_the_paces() {
    println!("| Allowance | Setting | Watched | Requests | Age watched | Age alone | Live |");
    for limit in [95, 11_500, 100_000] {
        for live in [1, 5, 15, 20] {
            for (name, hours) in [("never", 0.0..0.0), ("6 to 23 h", 6.0..23.0), ("4 h", 7.0..11.0)]
            {
                let day = Case::new(live, limit, hours).run();
                println!(
                    "| {limit} | {live} s | {name} | {} | {:.1} | {:.1} | {:.0} % |",
                    day.requests,
                    day.age_watched,
                    day.age_alone,
                    day.live * 100.0
                );
            }
        }
    }
}

/// At one second too: the attempts slow down before the first publication comes.
#[test]
fn a_source_without_dates_is_learned_in_two_minutes() {
    for live in [1, 5] {
        let mut case = Case::new(live, 100_000, 0.0..24.0);
        case.start = midnight() + DAY - 120.0;
        let told = case.run().told.unwrap();
        assert!((19.0..=21.0).contains(&told), "{live}: {told}");
    }
}

#[test]
fn no_setting_passes_the_limit() {
    for limit in [0, 10, 95, 2_000, 11_500] {
        for live in [1, 5] {
            let day = Case::new(live, limit, 0.0..24.0).run();
            assert!(day.requests <= limit, "{limit} {live}: {}", day.requests);
            assert!(day.shortest >= f64::from(live), "{}", day.shortest);
        }
    }
}

#[test]
fn a_good_allowance_goes_where_somebody_looks() {
    let day = Case::new(5, 11_500, 6.0..23.0).run();
    assert!(day.requests > 9_500, "it is used: {}", day.requests);
    assert!(day.age_watched < 20.0 && day.live > 0.99, "{} {}", day.age_watched, day.live);
    // The traffic joins positions 90 seconds apart at most.
    assert!(day.longest <= 90.0, "{}", day.longest);
    let alone = Case::new(5, 11_500, 0.0..0.0).run();
    assert!(alone.requests < 7_500 && alone.longest <= 90.0, "{}", alone.requests);
}

#[test]
fn without_a_key_visits_still_see_vehicles() {
    let alone = Case::new(5, 95, 0.0..0.0).run();
    assert!(alone.requests <= 4, "only the timetables: {}", alone.requests);
    let day = Case::new(5, 95, 8.0..8.08).run();
    assert!(day.live > 0.8, "{}", day.live);
    assert!(Case::new(5, 95, 0.0..24.0).run().requests >= 60);
}

#[test]
fn a_restart_in_the_day_keeps_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let open = |now| Budget::open(dir.path().join("requests"), 11_500, 4, now);
    let mut total = 0;
    for hour in [0.0, 9.0, 18.0] {
        // Each run goes on until midnight: the count is that of three days in one.
        let case = Case { start: midnight() + hour * 3_600.0, ..Case::new(1, 11_500, 0.0..24.0) };
        total += case.run_with(&open(case.start)).requests;
    }
    assert!(total <= 11_500, "{total}");
}

#[test]
fn a_silent_or_refusing_operator_is_not_harassed() {
    let noon = midnight() + DAY / 2.0;
    let count = |change: &dyn Fn(&mut Case)| {
        let mut case = Case::new(1, 100_000, 0.0..24.0);
        change(&mut case);
        case.run()
    };
    let usual = count(&|_| {});
    let silent = count(&|c| c.tec.silence = (noon, noon + 7_200.0));
    assert!(silent.requests < usual.requests, "{} {}", silent.requests, usual.requests);
    let refused = count(&|c| c.refused = (noon, noon + 7_200.0));
    // Eleven feeds, once a minute.
    assert!(refused.requests < usual.requests, "{} {}", refused.requests, usual.requests);
    // And it is followed again afterwards.
    assert!(silent.live > 0.9 && refused.live > 0.9 && usual.live > 0.99);
}
