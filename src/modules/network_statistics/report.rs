//! Adds up the days of a period, from the files of its months.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

use tracing::warn;

use super::block::{Block, GROUP, Head};
use super::calendar::is_working;
use super::cell::Tally;
use super::day::{HOUR_ROWS, steps_in};
use super::model::{Caveat, Cell, DayFilter, Period, Scope, Span, Unit};
use super::recorder::NetworkStatistics;
use crate::core::files::{ReadError, ReadResult};
use crate::core::time::{Day, date_from_day, month_start};

/// Observed shares further apart than this are not compared without a warning.
const COVERAGE_GAP: f64 = 0.15;
const LEAST_COVERAGE: f64 = 0.5;
/// The same for the share of weekends and public holidays.
const DAYS_GAP: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Network,
    Line(u32),
}

/// The figures of a group of days.
#[derive(Clone, Debug, Default)]
pub struct Figures {
    pub cell: Cell,
    /// Observed part of the time, 0 to 1: the mean of the carriers.
    pub coverage: f64,
    /// Days with an observation, and the working days among them.
    pub days: u32,
    pub working_days: u32,
    pub carriers: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Sums {
    pub total: Figures,
    /// One for each part that was asked for.
    pub parts: Vec<Figures>,
    pub hours: Vec<Cell>,
    /// For a line: whole months that are over only.
    pub line_hours: Option<Vec<Tally>>,
}

#[derive(Debug)]
pub enum ReportError {
    Read(ReadError),
    /// Nobody waits for the answer any more.
    Stopped,
}

impl From<ReadError> for ReportError {
    fn from(error: ReadError) -> Self {
        Self::Read(error)
    }
}

/// A group of days being added up.
#[derive(Default)]
struct Group {
    cell: Cell,
    /// Observed steps by carrier.
    seen: BTreeMap<String, u32>,
    expected: u32,
    days: u32,
    working_days: u32,
}

impl Group {
    fn finish(self, carriers: &BTreeSet<String>) -> Figures {
        let seen: u32 = carriers.iter().filter_map(|c| self.seen.get(c)).sum();
        let expected = f64::from(self.expected) * carriers.len() as f64;
        Figures {
            cell: self.cell,
            coverage: if expected > 0.0 { (f64::from(seen) / expected).min(1.0) } else { 0.0 },
            days: self.days,
            working_days: self.working_days,
            carriers: self.seen.into_iter().filter(|(_, n)| *n > 0).map(|(c, _)| c).collect(),
        }
    }
}

/// A period being read, with its parts.
struct Adder<'a> {
    scope: &'a Scope,
    span: Span,
    parts: &'a [Period],
    total: Group,
    groups: Vec<Group>,
    hours: Vec<Cell>,
    line_hours: Option<Vec<Tally>>,
    carriers: BTreeSet<String>,
}

impl<'a> Adder<'a> {
    fn new(scope: &'a Scope, span: Span, parts: &'a [Period]) -> Self {
        let mut adder = Self {
            scope,
            span,
            parts,
            total: Group::default(),
            groups: parts.iter().map(|_| Group::default()).collect(),
            hours: vec![Cell::default(); 24],
            line_hours: Some(vec![[0; 2]; 24]),
            carriers: BTreeSet::new(),
        };
        for day in (span.from..=span.to).filter(|day| scope.days.keeps(*day)) {
            let steps = steps_in(day);
            adder.groups_of(day).for_each(|group| group.expected += steps);
        }
        adder
    }

    /// The whole, and the part that holds this day.
    fn groups_of(&mut self, day: Day) -> impl Iterator<Item = &mut Group> {
        let part = self.parts.partition_point(|part| part.from <= day).checked_sub(1);
        let part = part.and_then(|part| self.groups.get_mut(part));
        std::iter::once(&mut self.total).chain(part)
    }

    /// Days of a month that were asked for and counted.
    fn days(&self, head: &Head) -> Vec<Day> {
        let days = head.month.max(self.span.from)..=(head.month + 30).min(self.span.to);
        days.filter(|day| self.scope.days.keeps(*day) && head.has(*day)).collect()
    }

    fn add_network(&mut self, block: &Block) -> ReadResult<()> {
        let cube = block.network()?;
        let days = self.days(&block.head);
        let columns = columns(&block.head, &days);
        for (at, series) in block.head.series.iter().enumerate() {
            if !self.scope.holds(series) {
                continue;
            }
            let mut each = vec![Cell::default(); days.len()];
            // The last row has no hour.
            let mut without_hour = Cell::default();
            for hour in 0..HOUR_ROWS {
                let sum = self.hours.get_mut(hour).unwrap_or(&mut without_hour);
                cube.add_columns(at * HOUR_ROWS + hour, &columns, sum, &mut each);
            }
            self.add_days(&days, &each);
        }
        Ok(())
    }

    fn add_days(&mut self, days: &[Day], cells: &[Cell]) {
        for (day, cell) in days.iter().zip(cells) {
            self.groups_of(*day).for_each(|group| group.cell.merge(cell));
        }
    }

    fn add_line(&mut self, block: &Block, number: u32) -> ReadResult<()> {
        let head = &block.head;
        let is_whole = is_whole(head, self.scope, self.span);
        if !is_whole {
            self.line_hours = None;
        }
        let lines = block.lines(number / GROUP)?;
        let Some(row) = lines.row(number) else { return Ok(()) };
        let days = self.days(head);
        let mut each = vec![Cell::default(); days.len()];
        lines.add_days(row, &columns(head, &days), &mut Cell::default(), &mut each);
        self.add_days(&days, &each);
        if !is_whole {
            return Ok(());
        }
        let mut rest = Cell::default();
        lines.add_rest(&mut rest, row);
        self.total.cell.merge(&rest);
        // Its days are not known, only its month.
        let month = self.parts.iter().position(|p| p.unit == Unit::Month && p.from == head.month);
        if let Some(group) = month.and_then(|month| self.groups.get_mut(month)) {
            group.cell.merge(&rest);
        }
        for (hour, sum) in self.line_hours.iter_mut().flatten().enumerate() {
            sum.iter_mut().zip(lines.hour(row, hour)).for_each(|(sum, count)| *sum += count);
        }
        Ok(())
    }

    /// Notes when these carriers were observed.
    fn watch(&mut self, head: &Head, carriers: &BTreeSet<String>) {
        self.carriers.extend(carriers.iter().cloned());
        for day in self.days(head) {
            let mut is_observed = false;
            for (at, (carrier, _)) in head.seen.iter().enumerate() {
                let steps = if carriers.contains(carrier) { head.steps(at, day) } else { 0 };
                if steps > 0 {
                    is_observed = true;
                    for group in self.groups_of(day) {
                        *group.seen.entry(carrier.clone()).or_default() += steps;
                    }
                }
            }
            if is_observed {
                for group in self.groups_of(day) {
                    group.days += 1;
                    group.working_days += u32::from(is_working(day));
                }
            }
        }
    }

    fn finish(self) -> Sums {
        let carriers = self.carriers;
        Sums {
            total: self.total.finish(&carriers),
            parts: self.groups.into_iter().map(|group| group.finish(&carriers)).collect(),
            hours: self.hours,
            line_hours: self.line_hours,
        }
    }
}

fn columns(head: &Head, days: &[Day]) -> Vec<usize> {
    days.iter().map(|day| (day - head.month) as usize).collect()
}

impl NetworkStatistics {
    fn months_in(&self, span: Span) -> Vec<Day> {
        // A period that has not begun.
        if span.to < span.from {
            return Vec::new();
        }
        self.catalog().months.range(month_start(span.from)..=span.to).map(|(m, _)| *m).collect()
    }

    /// `None` when the month cannot be read: a hole, not an error.
    fn month(&self, month: Day) -> ReadResult<Option<Block>> {
        // Closed between the two readings: the final file is there by then.
        for _ in 0..2 {
            for result in [self.files.read_closed(month), self.files.read_open(month)] {
                match result {
                    Ok(None) => {}
                    Err(error @ ReadError::Damaged(_)) => {
                        warn!(month, %error, "month not readable");
                        return Ok(None);
                    }
                    other => return other,
                }
            }
        }
        Ok(None)
    }

    pub fn sums(
        &self,
        subject: Subject,
        scope: &Scope,
        span: Span,
        parts: &[Period],
        stop: &AtomicBool,
    ) -> Result<Sums, ReportError> {
        let mut adder = Adder::new(scope, span, parts);
        for month in self.months_in(span) {
            if stop.load(Ordering::Relaxed) {
                return Err(ReportError::Stopped);
            }
            let Some(block) = self.month(month)? else { continue };
            let (added, carriers) = match subject {
                Subject::Network => (adder.add_network(&block), carriers_of(&block.head, scope)),
                Subject::Line(number) => {
                    let line = self.directory().line(number).map(|l| l.series.carrier.clone());
                    (adder.add_line(&block, number), line.into_iter().collect())
                }
            };
            match added {
                // Neither its trips nor its time count: a hole.
                Err(ReadError::Damaged(why)) => warn!(month, why, "month not readable"),
                other => {
                    other?;
                    adder.watch(&block.head, &carriers);
                }
            }
        }
        Ok(adder.finish())
    }

    /// Every line of the scope, added up.
    pub fn lines(
        &self,
        scope: &Scope,
        span: Span,
        stop: &AtomicBool,
    ) -> Result<BTreeMap<u32, Cell>, ReportError> {
        let is_wanted: Vec<bool> = {
            let directory = self.directory();
            let numbers = 0..directory.count() as u32;
            numbers.map(|n| directory.line(n).is_some_and(|l| scope.holds(&l.series))).collect()
        };
        let mut found: BTreeMap<u32, Cell> = BTreeMap::new();
        for month in self.months_in(span) {
            let Some(block) = self.month(month)? else { continue };
            let days: Vec<usize> = (month.max(span.from)..=(month + 30).min(span.to))
                .filter(|day| scope.days.keeps(*day) && block.head.has(*day))
                .map(|day| (day - month) as usize)
                .collect();
            for group in 0..block.groups() {
                if stop.load(Ordering::Relaxed) {
                    return Err(ReportError::Stopped);
                }
                let lines = match block.lines(group) {
                    Err(ReadError::Damaged(why)) => {
                        warn!(month, group, why, "lines not readable");
                        continue;
                    }
                    other => other?,
                };
                for (row, number) in lines.numbers.iter().enumerate() {
                    if !is_wanted.get(*number as usize).copied().unwrap_or(false) {
                        continue;
                    }
                    let sum = found.entry(*number).or_default();
                    lines.add_days(row, &days, sum, &mut []);
                    if is_whole(&block.head, scope, span) {
                        lines.add_rest(sum, row);
                    }
                }
            }
        }
        Ok(found)
    }
}

/// Carriers observed in a month that the question is about.
fn carriers_of(head: &Head, scope: &Scope) -> BTreeSet<String> {
    let is_wanted = |carrier: &&String| {
        let has_kind = || head.series.iter().any(|s| s.carrier == **carrier && scope.holds(s));
        scope.carrier.as_ref().is_none_or(|c| c == *carrier) && (scope.kind.is_none() || has_kind())
    };
    head.seen.iter().map(|(carrier, _)| carrier).filter(is_wanted).cloned().collect()
}

/// What has no date in a month only counts with the whole month, once it is
/// over: before, two successive answers would give away a single day.
fn is_whole(head: &Head, scope: &Scope, span: Span) -> bool {
    let last = head.month + Day::from(date_from_day(head.month).days_in_month()) - 1;
    head.closed && scope.days == DayFilter::All && span.from <= head.month && last <= span.to
}

/// What to keep in mind when these two are compared.
pub fn caveats(a: &Figures, b: &Figures) -> Vec<Caveat> {
    let mut found = Vec::new();
    if (a.coverage - b.coverage).abs() > COVERAGE_GAP || a.coverage.min(b.coverage) < LEAST_COVERAGE
    {
        found.push(Caveat::Coverage);
    }
    if a.carriers != b.carriers {
        found.push(Caveat::Carriers);
    }
    let working = |f: &Figures| f64::from(f.working_days) / f64::from(f.days.max(1));
    if (working(a) - working(b)).abs() > DAYS_GAP {
        found.push(Caveat::Days);
    }
    if a.cell.on_time_share().is_none() || b.cell.on_time_share().is_none() {
        found.push(Caveat::Sample);
    }
    found
}
