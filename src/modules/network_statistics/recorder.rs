//! Counts while the service runs, then moves the figures into longer and longer
//! files: quarter of an hour, day, month.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError, RwLock, RwLockReadGuard};

use anyhow::{Context, Result};
use tracing::{info, warn};

use super::answers::Answers;
use super::block::{Head, with_day};
use super::cell::Cell;
use super::day::{DayTotals, QUARTER, Quarter, STEP};
use super::directory::Directory;
use super::journal;
use super::model::LineInfo;
use super::repository::Files;
use crate::core::files::ReadError;
use crate::core::sync::lock;
use crate::core::time::{Day, local_day, month_start};
use crate::modules::statistics::model::Measure;
use crate::timetable::Timetable;
use crate::timetable::model::{METRO, TRAIN, TRAM, kind_bit};

/// A feed older than this tells nothing new.
const FRESH: i64 = 600;
/// Two readings of a feed further apart leave a hole.
const HOLE: i64 = 600;
/// A day of quarters, when the disk refuses to write.
const MAX_WAITING: usize = 96;
/// The quarters of a day stay this long after it is added to its month, to
/// repair the file of the month. Well under the 30 days of the positions.
const JOURNAL_DAYS: Day = 3;

#[derive(Default)]
struct Inner {
    start: i64,
    quarter: Quarter,
    /// The current quarter changed since it was last written.
    is_dirty: bool,
    /// Finished, not written yet.
    waiting: BTreeMap<i64, Quarter>,
    /// Last reading of the feed of each carrier.
    last_seen: BTreeMap<String, i64>,
}

impl Inner {
    /// Changes quarter when the clock did.
    fn at(&mut self, now: i64) -> &mut Quarter {
        let start = now - now.rem_euclid(QUARTER);
        if start > self.start {
            let done = std::mem::take(&mut self.quarter);
            if self.is_dirty && !done.is_empty() {
                self.waiting.insert(self.start, done);
                self.trim();
            }
            self.is_dirty = false;
            self.start = start;
        }
        &mut self.quarter
    }

    fn trim(&mut self) {
        while self.waiting.len() > MAX_WAITING {
            self.waiting.pop_first();
        }
    }

    fn watch(&mut self, now: i64, carrier: &str) {
        let last = self.last_seen.insert(carrier.to_owned(), now);
        let first = last.filter(|last| (0..=HOLE).contains(&(now - last))).unwrap_or(now);
        for step in first.div_euclid(STEP)..=now.div_euclid(STEP) {
            let time = step * STEP;
            if time + STEP <= self.start {
                continue;
            }
            let bit = 1 << (time.rem_euclid(QUARTER) / STEP);
            let mask = self.at(time).seen.entry(carrier.to_owned()).or_default();
            if *mask & bit == 0 {
                *mask |= bit;
                self.is_dirty = true;
            }
        }
    }
}

/// What is known about a month without opening its file.
#[derive(Clone, Debug, PartialEq)]
pub struct Month {
    pub closed: bool,
    pub days: u32,
}

/// What exists, kept in memory: a few bytes for each month.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub months: BTreeMap<Day, Month>,
    /// First and last day with an observation, by carrier.
    pub carriers: BTreeMap<String, (Day, Day)>,
}

impl Catalog {
    fn add(&mut self, head: &Head) {
        self.months.insert(head.month, Month { closed: head.closed, days: head.days });
        for (at, (carrier, _)) in head.seen.iter().enumerate() {
            let days = head.month..head.month + 31;
            let seen = |day: &Day| head.steps(at, *day) > 0;
            let (Some(first), Some(last)) = (days.clone().find(seen), days.rev().find(seen)) else {
                continue;
            };
            let known = self.carriers.entry(carrier.clone()).or_insert((first, last));
            *known = (known.0.min(first), known.1.max(last));
        }
    }

    /// First and last day with figures.
    pub fn range(&self) -> Option<(Day, Day)> {
        let (first, last) = (self.months.first_key_value()?, self.months.last_key_value()?);
        let last_day = 31 - last.1.days.leading_zeros() as Day;
        Some((first.0 + first.1.days.trailing_zeros() as Day, last.0 + last_day))
    }
}

pub struct NetworkStatistics {
    pub(super) files: Files,
    inner: Mutex<Inner>,
    directory: RwLock<Directory>,
    /// Version and number of the lines on the disk.
    saved: Mutex<(String, usize)>,
    catalog: RwLock<Catalog>,
    /// Bodies, a few kilobytes each.
    pub(super) answers: Answers<Vec<u8>>,
    /// Sums of the lines behind the rankings, some hundred kilobytes each: another
    /// order or another length does not read the files again.
    pub(super) sums_of_lines: Answers<BTreeMap<u32, Cell>>,
    /// One writer at a time.
    writer: Mutex<()>,
}

/// The lines of a timetable.
pub fn lines_of(t: &Timetable) -> Vec<LineInfo> {
    let kind = |route_type| match kind_bit(route_type) {
        TRAM => "tram",
        METRO => "metro",
        TRAIN => "train",
        _ => "bus",
    };
    let line = |route: &crate::timetable::model::Route| LineInfo {
        id: t.text(route.id).to_owned(),
        carrier: t.carrier_of(route).to_owned(),
        kind: kind(route.kind).to_owned(),
        short_name: t.text(route.short_name).to_owned(),
        long_name: t.text(route.long_name).to_owned(),
    };
    t.routes.iter().map(line).collect()
}

impl NetworkStatistics {
    /// Continues the quarter that a restart interrupted.
    pub fn open(dir: &Path, now: i64) -> Result<Self> {
        let files = Files::open(dir)?;
        let directory = files.read_lines()?;
        let mut catalog = Catalog::default();
        for month in files.open_months()? {
            if let Some(block) = files.read_open(month)? {
                catalog.add(&block.head);
            }
        }
        // After those in progress: the final file wins.
        for month in files.closed_months()? {
            match files.read_closed(month) {
                Ok(block) => block.iter().for_each(|block| catalog.add(&block.head)),
                Err(error @ ReadError::Damaged(_)) => {
                    warn!(month = %crate::core::time::month_of(month), %error, "month left out");
                }
                Err(error) => return Err(error.into()),
            }
        }
        let start = now - now.rem_euclid(QUARTER);
        let quarter = match journal::read(&files.journal(local_day(start))) {
            Ok(mut quarters) => quarters.remove(&start).unwrap_or_default(),
            Err(ReadError::Damaged(_)) => Quarter::default(),
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            files,
            inner: Mutex::new(Inner { start, quarter, ..Inner::default() }),
            directory: RwLock::new(directory),
            saved: Mutex::default(),
            catalog: RwLock::new(catalog),
            answers: Answers::new(32),
            sums_of_lines: Answers::new(4),
            writer: Mutex::default(),
        })
    }

    pub fn directory(&self) -> RwLockReadGuard<'_, Directory> {
        self.directory.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn catalog(&self) -> RwLockReadGuard<'_, Catalog> {
        self.catalog.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_collecting(&self, now: i64) -> bool {
        lock(&self.inner).last_seen.values().any(|last| now - last <= HOLE)
    }

    /// Learns the lines of a timetable. Costs nothing when it is known.
    pub fn learn(&self, t: &Timetable) {
        self.learn_lines(&t.version, || lines_of(t));
    }

    pub fn learn_lines(&self, version: &str, lines: impl FnOnce() -> Vec<LineInfo>) {
        if self.directory().version() == version {
            return;
        }
        let mut directory = self.directory.write().unwrap_or_else(PoisonError::into_inner);
        directory.update(version, &lines());
        info!(lines = directory.count(), "network statistics: lines of the new timetable");
    }

    /// The feed of delays of a carrier was read: unchanged, or with the passages
    /// counted from it. `feed_time` = when the operator made it.
    pub fn observe(
        &self,
        now: i64,
        feed_time: i64,
        carrier: &str,
        t: &Timetable,
        measures: &[Measure],
    ) {
        self.learn(t);
        self.count(now, feed_time, carrier, measures);
    }

    pub fn count(&self, now: i64, feed_time: i64, carrier: &str, measures: &[Measure]) {
        let directory = self.directory();
        let mut inner = lock(&self.inner);
        if now - feed_time <= FRESH {
            inner.watch(now, carrier);
        }
        for measure in measures.iter().filter(|m| m.main) {
            let Some(number) = directory.find(&measure.route) else { continue };
            inner.at(now).count(number, measure.delay, 1);
            inner.is_dirty = true;
        }
    }

    /// Writes what was counted, and moves finished days and months on. Can stop
    /// anywhere and start again. Blocking; to be called every ten minutes or so
    /// and when the service stops.
    pub fn flush(&self, now: i64) -> Result<()> {
        let _writer = lock(&self.writer);
        self.write_quarters(now)?;
        let today = local_day(now);
        for day in self.files.journal_days()?.into_iter().filter(|day| *day < today) {
            self.add_day(day, today)?;
        }
        for month in self.files.open_months()? {
            if month < month_start(today) {
                self.close_month(month)?;
            }
        }
        Ok(())
    }

    fn write_quarters(&self, now: i64) -> Result<()> {
        let quarters = {
            let mut inner = lock(&self.inner);
            inner.at(now);
            let mut quarters = std::mem::take(&mut inner.waiting);
            if std::mem::take(&mut inner.is_dirty) {
                quarters.insert(inner.start, inner.quarter.clone());
            }
            quarters
        };
        if quarters.is_empty() {
            return Ok(());
        }
        let result = self.store(&quarters);
        if result.is_err() {
            // Tried again at the next call. A newer count of a quarter wins.
            let mut inner = lock(&self.inner);
            for (start, quarter) in quarters {
                if start == inner.start {
                    inner.is_dirty = true;
                } else {
                    inner.waiting.entry(start).or_insert(quarter);
                }
            }
            inner.trim();
        }
        result
    }

    /// The names of the lines first: a number without a name would mean nothing.
    fn store(&self, quarters: &BTreeMap<i64, Quarter>) -> Result<()> {
        self.save_lines()?;
        let mut days: BTreeMap<Day, Vec<(i64, &Quarter)>> = BTreeMap::new();
        for (start, quarter) in quarters {
            days.entry(local_day(*start)).or_default().push((*start, quarter));
        }
        for (day, quarters) in days {
            journal::append(&self.files.journal(day), &quarters)?;
        }
        Ok(())
    }

    /// Writes the list of the lines when it changed.
    pub fn save_lines(&self) -> Result<()> {
        let mut saved = lock(&self.saved);
        let directory = self.directory();
        let state = (directory.version().to_owned(), directory.count());
        if *saved != state {
            self.files.write_lines(&directory)?;
            *saved = state;
        }
        Ok(())
    }

    /// Adds a finished day to its month, unless it is there already.
    fn add_day(&self, day: Day, today: Day) -> Result<()> {
        let month = month_start(day);
        let closed = self.files.closed_month(month).exists();
        if !closed {
            let known = self.files.read_open(month)?.is_some_and(|block| block.head.has(day));
            if !known {
                match journal::read(&self.files.journal(day)) {
                    Ok(quarters) => self.add_quarters(month, day, &quarters)?,
                    // Nothing to save in it; it leaves with its age.
                    Err(error @ ReadError::Damaged(_)) => warn!(day, %error, "day not counted"),
                    Err(error) => return Err(error.into()),
                }
            }
        }
        if day < today - JOURNAL_DAYS {
            self.files.remove_journal(day)?;
        }
        Ok(())
    }

    fn add_quarters(&self, month: Day, day: Day, quarters: &BTreeMap<i64, Quarter>) -> Result<()> {
        let mut totals = DayTotals::new(day);
        let directory = self.directory();
        for (start, quarter) in quarters {
            totals.add(*start, quarter, &directory);
        }
        self.write_day(month, totals, &directory)
    }

    fn write_day(&self, month: Day, totals: DayTotals, directory: &Directory) -> Result<()> {
        let day = totals.day;
        // A damaged file must not take the place of the version of the day before.
        self.files.check_open(month)?;
        let block = self.files.read_open(month)?;
        let bytes = with_day(block.as_ref(), month, totals, directory)?;
        self.files.write_open(month, &bytes)?;
        // Read back: the journal is only given up for a file that can be read.
        let written = self.files.read_open(month)?.filter(|block| block.head.has(day));
        self.know(&written.context("the month in progress cannot be read back")?.head);
        Ok(())
    }

    /// Adds a whole day at once: made-up history of a demonstration, and tests.
    pub fn import(&self, totals: DayTotals) -> Result<()> {
        let _writer = lock(&self.writer);
        self.write_day(month_start(totals.day), totals, &self.directory())
    }

    fn close_month(&self, month: Day) -> Result<()> {
        if self.files.closed_month(month).exists() {
            return Ok(self.files.remove_open(month)?);
        }
        let Some(block) = self.files.read_open(month)? else {
            return Ok(self.files.check_open(month)?);
        };
        let bytes = match block.close() {
            Err(ReadError::Damaged(_)) => {
                // The next call takes the version of the day before, then the
                // journal gives back what it lacks.
                return Ok(self.files.check_open(month)?);
            }
            other => other?,
        };
        self.files.write_closed(month, &bytes)?;
        info!(month = %crate::core::time::month_of(month), bytes = bytes.len(), "month closed");
        if let Some(block) = self.files.read_closed(month)? {
            self.know(&block.head);
        }
        Ok(())
    }

    fn know(&self, head: &Head) {
        self.catalog.write().unwrap_or_else(PoisonError::into_inner).add(head);
        self.answers.clear();
        self.sums_of_lines.clear();
    }
}
