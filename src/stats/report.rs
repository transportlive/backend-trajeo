//! Figures computed from passages: for a zone, a route or a stop.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::Serialize;

use super::cell::{Cell, MINIMUM_SAMPLE, quantile, share};
use super::day::{Crowding, Hours, MONTH, THIN};
use crate::history::block::STEP_SECONDS;
use crate::history::recorder::BLOCK_SECONDS;
use crate::history::zones::Passages;
use crate::time::{Day, format_day, local_day, local_hour, local_time_on, month_start};

/// Which part of a period was really recorded.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub from: i64,
    pub to: i64,
    /// 0 to 1.
    pub observed_share: f64,
}

/// Part of the period between two instants, ends included, that these recorded
/// steps cover. Three decimals.
fn observed(steps: u32, from: i64, to: i64) -> f64 {
    let expected = to.div_euclid(STEP_SECONDS) - (from + STEP_SECONDS - 1).div_euclid(STEP_SECONDS);
    let share = f64::from(steps) / (expected + 1).max(1) as f64;
    (share.min(1.0) * 1_000.0).round() / 1_000.0
}

impl Coverage {
    pub fn new(from: i64, to: i64, steps: u32) -> Self {
        Self { from, to, observed_share: observed(steps, from, to) }
    }
}

/// The part of a local day inside a period.
fn day_share(day: Day, steps: u32, from: i64, to: i64) -> f64 {
    let end = local_time_on(day + 1, 0) - 1;
    observed(steps, from.max(local_time_on(day, 0)), to.min(end))
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HourCount {
    pub hour: u8,
    pub count: Option<u64>,
    pub median_delay: Option<i32>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayCount {
    pub date: String,
    pub passages: Option<u64>,
    pub median_delay: Option<i32>,
    pub observed_share: f64,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteDelay {
    pub route_id: String,
    pub passages: u64,
    pub median_delay: Option<i32>,
    pub p90_delay: Option<i32>,
    pub on_time_share: Option<f64>,
}

#[derive(Debug, PartialEq)]
pub struct ZoneReport {
    pub coverage: Coverage,
    pub passages: Option<u64>,
    pub median_delay: Option<i32>,
    pub hours: Vec<HourCount>,
    pub routes: Vec<RouteDelay>,
    pub days: Vec<DayCount>,
}

/// A count that describes nobody: absent below five, zero included, and else to
/// the nearest five. One passage more or less rarely changes it, and never by
/// one, so that two answers cannot be subtracted to find a single bus.
pub fn published(count: u64) -> Option<u64> {
    is_enough(count).then(|| (count + 2) / 5 * 5)
}

/// Passages and known delays, in whole minutes.
#[derive(Default)]
struct Group {
    count: u64,
    minutes: Vec<i16>,
}

impl Group {
    fn quantile(&mut self, percent: u64) -> Option<i32> {
        self.minutes.sort_unstable();
        quantile(&self.minutes, percent).map(|m| i32::from(m) * 60)
    }

    /// Delays in the history are rounded to the minute: 0 to 2 is on time.
    /// Steps of 5 %, for the same reason as the counts.
    fn on_time_share(&self) -> Option<f64> {
        let on_time = self.minutes.iter().filter(|m| (0..=2).contains(*m)).count();
        let share = share(on_time as u64, self.minutes.len() as u64)?;
        Some((share * 20.0).round() / 20.0)
    }
}

/// What happened in a circle. Hours and days without any recording are absent;
/// so are the routes with too few passages.
pub fn zone_report(found: &Passages, from: i64, to: i64) -> ZoneReport {
    let mut hours: BTreeMap<u8, Group> = BTreeMap::new();
    let mut days: BTreeMap<Day, (u32, Group)> = BTreeMap::new();
    let mut steps = 0;
    for (block, mask) in &found.recorded {
        // The clocks change on the hour: a block has one hour and one day.
        hours.entry(local_hour(*block)).or_default();
        days.entry(local_day(*block)).or_default().0 += mask.count_ones();
        steps += mask.count_ones();
    }
    let mut routes: Vec<Group> = found.routes.iter().map(|_| Group::default()).collect();
    let mut all = Group::default();
    for passage in &found.list {
        let block = passage.time - passage.time.rem_euclid(BLOCK_SECONDS);
        let groups = [
            &mut all,
            &mut routes[passage.route as usize],
            hours.entry(local_hour(block)).or_default(),
            &mut days.entry(local_day(block)).or_default().1,
        ];
        for group in groups {
            group.count += 1;
            group.minutes.extend(passage.delay);
        }
    }
    let mut routes: Vec<RouteDelay> = found
        .routes
        .iter()
        .zip(&mut routes)
        // Vehicles whose trip is unknown have no route.
        .filter(|(id, _)| !id.is_empty())
        .filter_map(|(id, group)| {
            Some(RouteDelay {
                route_id: id.clone(),
                passages: published(group.count)?,
                median_delay: group.quantile(50),
                p90_delay: group.quantile(90),
                on_time_share: group.on_time_share(),
            })
        })
        .collect();
    sort_routes(&mut routes);
    ZoneReport {
        coverage: Coverage::new(from, to, steps),
        passages: published(all.count),
        median_delay: all.quantile(50),
        hours: hours
            .into_iter()
            .map(|(hour, mut g)| HourCount {
                hour,
                count: published(g.count),
                median_delay: g.quantile(50),
            })
            .collect(),
        routes,
        days: days
            .into_iter()
            .map(|(day, (steps, mut group))| DayCount {
                date: format_day(day),
                passages: published(group.count),
                median_delay: group.quantile(50),
                observed_share: day_share(day, steps, from, to),
            })
            .collect(),
    }
}

fn sort_routes(routes: &mut [RouteDelay]) {
    routes.sort_by(|a, b| b.passages.cmp(&a.passages).then_with(|| a.route_id.cmp(&b.route_id)));
}

/// A question answered from the hourly files, read day by day.
#[derive(Clone)]
pub enum Question {
    RoutePunctuality {
        route: String,
    },
    RouteByHour {
        route: String,
    },
    /// The platforms of a stop.
    StopReliability {
        stops: Vec<String>,
    },
    CrowdingByHour {
        route: String,
    },
    /// Cancellations on some routes.
    Cancellations {
        routes: Vec<String>,
    },
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayPunctuality {
    pub date: String,
    pub passages: u64,
    pub on_time_share: Option<f64>,
    pub network_on_time_share: Option<f64>,
    pub observed_share: f64,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HourDelay {
    pub hour: u8,
    pub passages: u64,
    pub median_delay: Option<i32>,
    pub p90_delay: Option<i32>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct HourCrowding {
    pub hour: u8,
    pub reports: u32,
    pub seats: u32,
    pub standing: u32,
    pub full: u32,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum Answer {
    RoutePunctuality {
        on_time_share: Option<f64>,
        network_on_time_share: Option<f64>,
        days: Vec<DayPunctuality>,
    },
    RouteByHour {
        hours: Vec<HourDelay>,
    },
    StopReliability {
        median_delay: Option<i32>,
        p90_delay: Option<i32>,
        on_time_share: Option<f64>,
        routes: Vec<RouteDelay>,
    },
    CrowdingByHour {
        hours: Vec<HourCrowding>,
    },
    /// In the order of the question.
    #[serde(skip)]
    Cancellations(Vec<u32>),
}

/// Sums for one question, one day after the other.
#[derive(Default)]
struct Sums {
    total: Cell,
    network: Cell,
    by_hour: BTreeMap<u8, (Cell, Crowding)>,
    by_route: BTreeMap<String, Cell>,
    days: Vec<DayPunctuality>,
}

fn network(hours: &Hours) -> Cell {
    let mut sum = Cell::default();
    hours.network.values().for_each(|c| sum.merge(c));
    sum
}

impl Sums {
    fn add(
        &mut self,
        question: &Question,
        day: Day,
        h: &Hours,
        from: i64,
        to: i64,
    ) -> anyhow::Result<()> {
        // Older days only have totals; the rest is in the file of their month.
        let by_day = matches!(question, Question::RoutePunctuality { .. });
        if h.magic() == if by_day { MONTH } else { THIN } {
            return Ok(());
        }
        match question {
            Question::RoutePunctuality { route } => {
                let mut own = Cell::default();
                h.route(route)?.values().for_each(|(c, _)| own.merge(c));
                let network = network(h);
                self.days.push(DayPunctuality {
                    date: format_day(day),
                    passages: own.count(),
                    on_time_share: own.on_time_share(),
                    network_on_time_share: network.on_time_share(),
                    observed_share: day_share(day, h.steps.iter().sum(), from, to),
                });
                self.total.merge(&own);
                self.network.merge(&network);
            }
            Question::RouteByHour { route } | Question::CrowdingByHour { route } => {
                for (hour, (cell, reports)) in h.route(route)? {
                    let sum = self.by_hour.entry(hour).or_default();
                    sum.0.merge(&cell);
                    sum.1.iter_mut().zip(reports).for_each(|(a, b)| *a += b);
                    self.total.merge(&cell);
                }
            }
            Question::StopReliability { stops } => {
                for (_, route, cells) in h.stops(stops)? {
                    let sum = self.by_route.entry(route).or_default();
                    for cell in cells.values() {
                        sum.merge(cell);
                        self.total.merge(cell);
                    }
                }
            }
            Question::Cancellations { routes } => {
                for route in routes {
                    let sum = self.by_route.entry(route.clone()).or_default();
                    for (cell, _) in h.route(route)?.values() {
                        sum.merge(cell);
                        self.total.merge(cell);
                    }
                }
            }
        }
        Ok(())
    }

    /// The figures and the number of passages, or reports, behind them.
    fn finish(self, question: &Question, watched: &BTreeSet<u8>) -> (u64, Answer) {
        let Self { total, network, mut by_hour, by_route, days } = self;
        let mut hour = |hour: u8| by_hour.remove(&hour).unwrap_or_default();
        match question {
            Question::RoutePunctuality { .. } => {
                let answer = Answer::RoutePunctuality {
                    on_time_share: total.on_time_share(),
                    network_on_time_share: network.on_time_share(),
                    days,
                };
                (total.count(), answer)
            }
            Question::RouteByHour { .. } => {
                let row = |h: &u8| {
                    let (cell, _) = hour(*h);
                    HourDelay {
                        hour: *h,
                        passages: cell.count(),
                        median_delay: cell.quantile(50),
                        p90_delay: cell.quantile(90),
                    }
                };
                (total.count(), Answer::RouteByHour { hours: watched.iter().map(row).collect() })
            }
            Question::CrowdingByHour { .. } => {
                let row = |h: &u8| {
                    let (_, [seats, standing, full]) = hour(*h);
                    HourCrowding {
                        hour: *h,
                        reports: seats + standing + full,
                        seats,
                        standing,
                        full,
                    }
                };
                let hours: Vec<HourCrowding> = watched.iter().map(row).collect();
                let reports = hours.iter().map(|h| u64::from(h.reports)).sum();
                (reports, Answer::CrowdingByHour { hours })
            }
            Question::StopReliability { .. } => {
                let row = |(route_id, cell): (String, Cell)| RouteDelay {
                    route_id,
                    passages: cell.count(),
                    median_delay: cell.quantile(50),
                    p90_delay: cell.quantile(90),
                    on_time_share: cell.on_time_share(),
                };
                let mut routes: Vec<RouteDelay> =
                    by_route.into_iter().map(row).filter(|r| r.passages > 0).collect();
                sort_routes(&mut routes);
                let answer = Answer::StopReliability {
                    median_delay: total.quantile(50),
                    p90_delay: total.quantile(90),
                    on_time_share: total.on_time_share(),
                    routes,
                };
                (total.count(), answer)
            }
            Question::Cancellations { routes } => {
                let of = |id: &String| by_route.get(id).map_or(0, |c| c.cancelled);
                let list = routes.iter().map(of).collect();
                (total.count() + u64::from(total.cancelled), Answer::Cancellations(list))
            }
        }
    }
}

/// Answers all the questions with a single pass over the days from `first` to
/// the present. Blocking; gives up when `stop` says so.
pub fn answer(
    stats: &super::Stats,
    questions: &[Question],
    first: Day,
    now: i64,
    stop: impl Fn() -> bool,
) -> Option<(Coverage, Vec<(u64, Answer)>)> {
    let from = local_time_on(first, 0);
    let mut sums: Vec<Sums> = questions.iter().map(|_| Sums::default()).collect();
    let mut steps = 0;
    let mut watched = BTreeSet::new();
    let add = |sums: &mut Vec<Sums>, day: Day, hours: &Hours| {
        for (question, sum) in questions.iter().zip(sums) {
            if let Err(error) = sum.add(question, day, hours, from, now) {
                tracing::warn!(day, %error, "statistics not readable");
            }
        }
    };
    for day in first..=local_day(now) {
        if stop() {
            return None;
        }
        let Some(hours) = stats.hours(day) else { continue };
        let recorded = (0..).zip(hours.steps).filter(|(_, n)| *n > 0);
        watched.extend(recorded.map(|(hour, _): (u8, u32)| hour));
        steps += hours.steps.iter().sum::<u32>();
        add(&mut sums, day, &hours);
        // Months that are only partly in the period are left out.
        if day == month_start(day)
            && let Some(month) = stats.month(day)
        {
            add(&mut sums, day, &month);
        }
    }
    let answers =
        questions.iter().zip(sums).map(|(q, sum)| sum.finish(q, &watched)).collect::<Vec<_>>();
    Some((Coverage::new(from, now, steps), answers))
}

pub fn is_enough(sample: u64) -> bool {
    sample >= MINIMUM_SAMPLE
}

/// Distinct ids, for lists that come from a client.
pub fn distinct(ids: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.iter().filter(|id| seen.insert(id.as_str())).cloned().collect()
}
