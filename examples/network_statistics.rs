//! Development only: years of made-up statistics of the network, for the
//! demonstration, and what they cost in disk, memory and time.
//!
//! The figures come from a formula, not from the operators. A server in replay
//! mode reads them in `<data>/demo/network-statistics` and says `demo: true`.
//!
//! Usage: network_statistics <sources> <folder> <last day> <days> [scale]
//!        network_statistics measure <folder> <last day> <days>
//!
//! `sources`: timetables (`*.bin`) of the carriers, separated by commas, or a file
//! `volumes.csv` with the trips of a typical week:
//! `carrier,kind,route,short,long,hour,workday,saturday,sunday`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use bus_backend::core::time::{
    Day, date_from_day, format_day, iso_weekday, local_time_on, parse_iso_date,
};
use bus_backend::modules::network_statistics::day::{DayTotals, Quarter};
use bus_backend::modules::network_statistics::model::{LineInfo, Order, Period, Scope, Unit};
use bus_backend::modules::network_statistics::report::Subject;
use bus_backend::modules::network_statistics::service::{Question, compute};
use bus_backend::modules::network_statistics::{NetworkStatistics, lines_of};
use bus_backend::timetable::{Timetable, snapshot};

const MARKER: &str =
    "Synthetic figures, made by examples/network_statistics.rs. Nothing here was measured.\n";

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Mean 0, deviation about 1.
    fn normal(&mut self) -> f64 {
        (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
    }

    /// A whole number whose mean is `value`.
    fn around(&mut self, value: f64) -> u32 {
        value as u32 + u32::from(self.unit() < value.fract())
    }
}

/// Trips by hour on a working day, a Saturday and a Sunday.
type Volumes = BTreeMap<u8, [f64; 3]>;

fn from_timetable(t: &Timetable) -> Vec<(LineInfo, Volumes)> {
    let base = (t.base_day..).find(|day| iso_weekday(*day) == 2).unwrap_or(t.base_day) + 7;
    let mut lines: Vec<(LineInfo, Volumes)> =
        lines_of(t).into_iter().map(|info| (info, Volumes::new())).collect();
    for trip in 0..t.trips.len() as u32 {
        let hour = (t.departure(trip, 0) / 3_600 % 24) as u8;
        for (at, day) in [base, base + 4, base + 5].into_iter().enumerate() {
            if t.trip_runs_on(trip, day) {
                let route = t.pattern_of(trip).route as usize;
                lines[route].1.entry(hour).or_default()[at] += 1.0;
            }
        }
    }
    lines
}

fn from_csv(path: &Path) -> Result<Vec<(LineInfo, Volumes)>> {
    let mut lines: BTreeMap<String, (LineInfo, Volumes)> = BTreeMap::new();
    for row in csv::Reader::from_path(path)?.records() {
        let row = row?;
        let text = |at: usize| row.get(at).unwrap_or_default().to_owned();
        let info = LineInfo {
            carrier: text(0),
            kind: text(1),
            id: text(2),
            short_name: text(3),
            long_name: text(4),
        };
        let number = |at: usize| text(at).parse::<f64>().context("not a number");
        let trips = [number(6)?, number(7)?, number(8)?];
        let line = lines.entry(info.id.clone()).or_insert_with(|| (info, Volumes::new()));
        line.1.insert(text(5).parse()?, trips);
    }
    Ok(lines.into_values().collect())
}

/// Some whole days, some hours and some odd quarters were not recorded.
fn is_missing(day: Day, hour: u8, quarter: i64) -> bool {
    let part = Random(day as u64 / 97).unit();
    let outage = day % 97 < 3 && part < 0.5;
    let evening = day % 41 == 7 && hour >= 15;
    outage
        || evening
        || Random((day as u64) << 8 ^ u64::from(hour) << 3 ^ quarter as u64).unit() < 0.01
}

fn day_of(
    stats: &NetworkStatistics,
    lines: &[(LineInfo, Volumes)],
    day: Day,
    scale: f64,
) -> DayTotals {
    let directory = stats.directory();
    let date = date_from_day(day);
    let column = match iso_weekday(day) {
        6 => 1,
        7 => 2,
        _ => 0,
    };
    let mut today = Random(day as u64);
    // Weather and works, autumn, and a slow trend.
    let season = [1.0, 1.0, 0.95, 0.9, 0.9, 0.95, 0.75, 0.75, 1.1, 1.2, 1.3, 1.15];
    let trend = 1.25 - 0.06 * f64::from(date.year() - 2022);
    let trouble = (0.7 + today.unit() * 0.7) * season[date.month() as usize - 1] * trend.max(0.6);
    let strike = today.unit() < 0.008;
    let mut hours: Vec<Quarter> = vec![Quarter::default(); 24];
    for (info, volumes) in lines {
        let Some(number) = directory.find(&info.id) else { continue };
        let mut random = Random(u64::from(number) << 24 ^ day as u64);
        let habit = Random(u64::from(number) ^ 0x51ed).unit() * 1.6;
        let trains = if info.kind == "train" { 0.8 } else { 1.0 };
        for (hour, trips) in volumes {
            let peak = match hour {
                7 | 8 => 1.7,
                16 | 17 => 2.0,
                6 | 9 | 15 | 18 => 1.2,
                _ => 0.6,
            };
            for _ in 0..random.around(trips[column] * scale) {
                let lost = if strike { 0.4 } else { 0.012 + 0.01 * habit };
                let delay = (random.unit() >= lost).then(|| {
                    let pace = habit * peak * trouble * trains * (0.5 + random.unit());
                    let accident = if random.unit() < 0.02 { random.unit() * 1_200.0 } else { 0.0 };
                    (random.normal() * 45.0 + 20.0 + pace * 50.0 + accident) as i32
                });
                hours[usize::from(*hour)].count(number, delay, 1);
            }
        }
    }
    let mut totals = DayTotals::new(day);
    let carriers: std::collections::BTreeSet<&String> =
        lines.iter().map(|l| &l.0.carrier).collect();
    for (hour, counted) in (0u8..).zip(&mut hours) {
        for quarter in 0..4 {
            if is_missing(day, hour, quarter) {
                continue;
            }
            // The trips of an hour all come with its first quarter.
            let mut part = if quarter == 0 { std::mem::take(counted) } else { Quarter::default() };
            part.seen = carriers.iter().map(|c| ((*c).clone(), 0b111)).collect();
            totals.add(local_time_on(day, hour as i8) + quarter * 900, &part, &directory);
        }
    }
    totals
}

fn resident() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));
    let kilobytes = line.and_then(|l| l.split_whitespace().next()?.parse::<f64>().ok());
    kilobytes.unwrap_or(0.0) / 1_024.0
}

fn size_of(folder: &Path) -> Result<u64> {
    let mut size = 0;
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        size +=
            if entry.path().is_dir() { size_of(&entry.path())? } else { entry.metadata()?.len() };
    }
    Ok(size)
}

fn measure(folder: &Path, last: Day, days: i32) -> Result<()> {
    let before = resident();
    let started = Instant::now();
    let stats = NetworkStatistics::open(folder, local_time_on(last + 1, 12))?;
    println!(
        "open: {:.1} ms, {:+.1} MB resident",
        started.elapsed().as_secs_f64() * 1e3,
        resident() - before
    );
    let bytes = size_of(&folder.join("months"))? as f64;
    println!(
        "months: {:.2} MB, {:.2} MB for a year",
        bytes / 1e6,
        bytes / f64::from(days) * 365.25 / 1e6
    );
    let line = Subject::Line(0);
    let network = Subject::Network;
    let mut questions = Vec::new();
    for unit in Unit::ALL {
        let period = Period::of(unit, last - 40);
        for (name, subject) in [("network", network), ("line", line)] {
            let scope = Scope::default();
            questions.push((
                format!("{name} {period}, 5 years"),
                Question::Report { subject, scope, period, years: 5 },
            ));
        }
        questions.push((
            format!("ranking {period}"),
            Question::Ranking { scope: Scope::default(), period, order: Order::Late, limit: 20 },
        ));
    }
    let stop = AtomicBool::new(false);
    for (name, question) in questions {
        let mut times = Vec::new();
        let mut size = 0;
        for _ in 0..9 {
            let started = Instant::now();
            let body = compute(&stats, &question, true, &stop);
            size = body.map_err(|e| anyhow::anyhow!("{e:?}"))?.len();
            times.push(started.elapsed().as_secs_f64() * 1e3);
        }
        times.sort_by(f64::total_cmp);
        println!("{name}: {:.1} ms, worst {:.1} ms, {size} bytes", times[4], times[8]);
    }
    println!("after the answers: {:+.1} MB resident", resident() - before);
    Ok(())
}

fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let [mode, folder, last, days] = &arguments[..]
        && mode == "measure"
    {
        let last = parse_iso_date(last).context("the last day is written 2027-03-05")?;
        return measure(Path::new(folder), last, days.parse()?);
    }
    let [sources, folder, last, days, rest @ ..] = &arguments[..] else {
        bail!("usage: network_statistics <sources> <folder> <last day> <days> [scale]");
    };
    let folder = Path::new(folder);
    let last = parse_iso_date(last).context("the last day is written 2027-03-05")?;
    let days: i32 = days.parse()?;
    let scale = rest.first().map_or(Ok(1.0), |text| text.parse())?;
    let mut lines = Vec::new();
    for source in sources.split(',').map(Path::new) {
        lines.extend(if source.extension().is_some_and(|e| e == "csv") {
            from_csv(source)?
        } else {
            from_timetable(&snapshot::load(source)?)
        });
    }
    std::fs::create_dir_all(folder)?;
    std::fs::write(folder.join("SYNTHETIC"), MARKER)?;
    let first = last - days + 1;
    let stats = NetworkStatistics::open(folder, local_time_on(first, 0))?;
    stats.learn_lines("synthetic", || lines.iter().map(|(info, _)| info.clone()).collect());
    let (mut trips, mut adding, mut closing) = (0u64, Vec::new(), Vec::new());
    for day in first..=last {
        let totals = day_of(&stats, &lines, day, scale);
        trips += totals
            .lines
            .values()
            .map(|l| l.cell.measured() + u64::from(l.cell.cancelled))
            .sum::<u64>();
        let started = Instant::now();
        stats.import(totals)?;
        adding.push(started.elapsed().as_secs_f64() * 1e3);
        let started = Instant::now();
        // On the first day of a month, the one before becomes final.
        stats.flush(local_time_on(day + 1, 1))?;
        if date_from_day(day + 1).day() == 1 {
            closing.push(started.elapsed().as_secs_f64() * 1e3);
            println!("{}", format_day(day));
        }
    }
    stats.save_lines()?;
    adding.sort_by(f64::total_cmp);
    closing.sort_by(f64::total_cmp);
    println!("{} lines, {} trips a day", lines.len(), trips / days.max(1) as u64);
    println!(
        "adding a day: {:.0} ms, worst {:.0} ms",
        adding[adding.len() / 2],
        adding[adding.len() - 1]
    );
    println!("closing a month: {:.0} ms", closing.get(closing.len() / 2).copied().unwrap_or(0.0));
    println!("resident at the end: {:.1} MB", resident());
    Ok(())
}
