//! Which departure to take to arrive on time 9 times out of 10.
//!
//! The candidates are the departures of the next day of the commute, today
//! included until the last of them has left, in the current timetable. Each is judged by what was measured at the arrival stop
//! for the same line at the same scheduled minute, on the same weekdays.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::Serialize;

use super::Stats;
use super::cell::quantile;
use super::day::Timed;
use super::report::Coverage;
use crate::gtfs::Timetable;
use crate::time::{
    Day, format_day, iso_weekday, local_day, local_minutes, local_time_on, service_origin,
};

/// Fewer days than this prove nothing about "9 times out of 10".
pub const MINIMUM_DAYS: u32 = 10;
/// The next day of service is looked for this far.
const HORIZON: Day = 14;

/// Stops are platforms. Minutes since midnight, on the clock.
#[derive(Clone, Debug)]
pub struct Commute {
    pub from: Vec<String>,
    pub to: Vec<String>,
    /// Empty = all.
    pub routes: Vec<String>,
    /// Bit 0 = Monday.
    pub days: u8,
    pub earliest: u16,
    pub latest: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Departure {
    pub leaves: u16,
    /// Scheduled minute at the arrival stop.
    pub arrives: u16,
    pub route: String,
    pub stop: String,
}

#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommuteReport {
    /// Median, in seconds, of all the departures of the period.
    pub usual_delay: Option<i32>,
    pub cancelled_share: Option<f64>,
    #[serde(rename = "departureFor90")]
    pub departure_for_90: Option<String>,
    pub arrive_by: String,
    pub departure_route_id: Option<String>,
    /// Days behind the advice, and share of them that arrived on time.
    pub departure_sample: Option<u32>,
    pub departure_on_time_share: Option<f64>,
    /// Day whose timetable was read.
    pub departure_date: Option<String>,
}

fn clock(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

impl Commute {
    fn includes(&self, day: Day) -> bool {
        self.days >> (iso_weekday(day) - 1) & 1 == 1
    }

    /// Direct departures of one day that leave and arrive inside the window.
    pub fn departures(&self, t: &Timetable, day: Day) -> BTreeSet<Departure> {
        let ids = |list: &[String]| -> HashSet<u32> {
            list.iter().filter_map(|id| t.find_stop(id)).collect()
        };
        let (from, to) = (ids(&self.from), ids(&self.to));
        let mut found = BTreeSet::new();
        for usage in from.iter().flat_map(|stop| t.stop_uses(*stop)) {
            let pattern = &t.patterns[usage.pattern as usize];
            let route = t.text(t.routes[pattern.route as usize].id);
            if !self.routes.is_empty() && !self.routes.iter().any(|r| r == route) {
                continue;
            }
            let arrival = (usage.position + 1..pattern.stop_count)
                .find(|p| to.contains(&t.stop_at(pattern, *p)));
            let Some(arrival) = arrival else { continue };
            // Trips after midnight belong to the service of the day before.
            for service in [day - 1, day] {
                for trip in pattern.trips().filter(|trip| t.trip_runs_on(*trip, service)) {
                    let at = |p| service_origin(service) + i64::from(t.departure(trip, p));
                    let (leaves, arrives) = (at(usage.position), at(arrival));
                    if local_day(leaves) != day || local_day(arrives) != day {
                        continue;
                    }
                    let (leaves, arrives) = (local_minutes(leaves), local_minutes(arrives));
                    if leaves >= self.earliest && arrives <= self.latest {
                        found.insert(Departure {
                            leaves,
                            arrives,
                            route: route.to_owned(),
                            stop: t
                                .text(t.stops[t.stop_at(pattern, arrival) as usize].id)
                                .to_owned(),
                        });
                    }
                }
            }
        }
        found
    }

    /// The report, the number of measured or cancelled arrivals behind it, and
    /// the period. Blocking.
    pub fn report(
        &self,
        stats: &Stats,
        t: &Timetable,
        now: i64,
        history_days: i64,
    ) -> (Coverage, u64, CommuteReport) {
        let today = local_day(now);
        // Today counts as long as one of its departures can still be taken.
        let is_open = |day: Day, departures: &BTreeSet<Departure>| {
            departures.last().is_some_and(|d| day > today || d.leaves >= local_minutes(now))
        };
        let next = (today..today + HORIZON)
            .filter(|d| self.includes(*d))
            .map(|day| (day, self.departures(t, day)))
            .find(|(day, departures)| is_open(*day, departures));
        let departures = next.as_ref().map(|(_, d)| d.clone()).unwrap_or_default();

        let first = today - history_days as Day + 1;
        let (mut steps, mut rows) = (0, Vec::new());
        for day in first..=today {
            if let Some((recorded, found)) = stats.stop_times(day, &self.to) {
                steps += recorded;
                rows.extend(found.into_iter().filter(|r| self.includes(r.day)));
            }
        }
        let (sample, mut report) = self.judge(&departures, &rows);
        report.departure_date = next.map(|(day, _)| format_day(day));
        (Coverage::new(local_time_on(first, 0), now, steps), sample, report)
    }

    fn judge(&self, departures: &BTreeSet<Departure>, rows: &[Timed]) -> (u64, CommuteReport) {
        let mut arrivals: HashMap<(String, String, u16), Vec<Option<i32>>> = HashMap::new();
        for row in rows {
            arrivals
                .entry((row.route.clone(), row.stop.clone(), row.minute))
                .or_default()
                .push(row.delay);
        }
        let key = |d: &Departure| (d.route.clone(), d.stop.clone(), d.arrives);
        let of = |d: &Departure| arrivals.get(&key(d)).map_or(&[][..], Vec::as_slice);
        let mut report =
            CommuteReport { arrive_by: clock(self.latest), ..CommuteReport::default() };
        let mut counted = HashSet::new();
        let mut delays = Vec::new();
        let (mut sample, mut cancelled) = (0u64, 0u64);
        for d in departures {
            if counted.insert((&d.route, &d.stop, d.arrives)) {
                sample += of(d).len() as u64;
                cancelled += of(d).iter().filter(|a| a.is_none()).count() as u64;
                delays.extend(of(d).iter().flatten().copied());
            }
        }
        delays.sort_unstable();
        report.usual_delay = quantile(&delays, 50);
        report.cancelled_share = super::cell::share(cancelled, sample);
        // The last departure that is good enough. A cancelled bus is not.
        for d in departures.iter().rev() {
            let margin = (i32::from(self.latest) - i32::from(d.arrives)) * 60;
            let count = of(d).len() as u32;
            let good = of(d).iter().flatten().filter(|delay| **delay <= margin).count() as u32;
            if count >= MINIMUM_DAYS && good * 10 >= count * 9 {
                report.departure_for_90 = Some(clock(d.leaves));
                report.departure_route_id = Some(d.route.clone());
                report.departure_sample = Some(count);
                report.departure_on_time_share = Some(f64::from(good) / f64::from(count));
                break;
            }
        }
        (sample, report)
    }
}
