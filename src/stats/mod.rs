//! Statistics by route, stop and hour, computed while the service runs and kept
//! longer than the positions. They hold no trip, no vehicle and no rider.

pub mod area;
pub mod cell;
pub mod commute;
pub mod day;
mod file;
mod month;
pub mod report;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use tracing::warn;

use crate::history::block::STEP_SECONDS;
use crate::time::{Day, format_day, local_day, month_start, months_before, parse_iso_date};
use day::{
    BLOCK_SECONDS, DayData, HOURLY as WHOLE_DAY, Hours, Measure, Quarter, Timed, quarter_of,
    read_stops,
};

/// Hourly statistics are kept this long.
pub const HOURLY_MONTHS: i32 = 25;
/// Quarters waiting for a disk that refuses to write.
const MAX_WAITING: usize = 8;

#[derive(Default)]
struct Inner {
    start: i64,
    quarter: Quarter,
    /// Finished, not written yet.
    waiting: Vec<(i64, Quarter)>,
}

impl Inner {
    /// Changes quarter when the clock did.
    fn at(&mut self, now: i64) -> &mut Quarter {
        let start = now - now.rem_euclid(BLOCK_SECONDS);
        if start > self.start {
            let done = std::mem::take(&mut self.quarter);
            if done != Quarter::default() {
                self.waiting.push((self.start, done));
                self.trim();
            }
            self.start = start;
        }
        &mut self.quarter
    }

    fn trim(&mut self) {
        let extra = self.waiting.len().saturating_sub(MAX_WAITING);
        self.waiting.drain(..extra);
    }
}

pub struct Stats {
    dir: PathBuf,
    inner: Mutex<Inner>,
    /// One writer at a time.
    files: Mutex<()>,
}

const DETAIL: (&str, &str) = ("detail", "bsd");
const HOURLY: (&str, &str) = ("hourly", "bsh");
/// Named after the first day of the month.
const MONTHLY: (&str, &str) = ("monthly", "bsm");

impl Stats {
    /// Continues the quarter that a restart interrupted.
    pub fn open(dir: &Path, now: i64) -> Result<Self> {
        for (name, _) in [DETAIL, HOURLY, MONTHLY] {
            fs::create_dir_all(dir.join(name))?;
        }
        let stats = Self { dir: dir.to_owned(), inner: Mutex::default(), files: Mutex::default() };
        let start = now - now.rem_euclid(BLOCK_SECONDS);
        let day = local_day(start);
        let known = DayData::load(&stats.path(DETAIL, day), day);
        let quarter = match (known, quarter_of(day, start)) {
            (Ok(data), Some(index)) => data.quarter(index),
            (Err(error), _) => {
                warn!(%error, "statistics of today not readable");
                Quarter::default()
            }
            _ => Quarter::default(),
        };
        *stats.lock() = Inner { start, quarter, waiting: Vec::new() };
        Ok(stats)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn path(&self, (name, extension): (&str, &str), day: Day) -> PathBuf {
        self.dir.join(name).join(format!("{}.{extension}", format_day(day)))
    }

    pub fn observe(&self, now: i64, measures: Vec<Measure>) {
        self.lock().at(now).measures.extend(measures);
    }

    /// A new voice about the crowding on a route, level 1 to 3.
    pub fn crowding(&self, now: i64, route_id: &str, level: u8) {
        let mut inner = self.lock();
        let reports = inner.at(now).crowding.entry(route_id.to_owned()).or_default();
        if let Some(count) = usize::from(level).checked_sub(1).and_then(|l| reports.get_mut(l)) {
            *count += 1;
        }
    }

    /// Notes whether the service was watching, and writes the finished quarters.
    /// Blocking.
    pub fn tick(&self, now: i64, is_watching: bool) -> Result<()> {
        let waiting = {
            let mut inner = self.lock();
            let step = now.rem_euclid(BLOCK_SECONDS) / STEP_SECONDS;
            inner.at(now).steps |= u32::from(is_watching) << step;
            std::mem::take(&mut inner.waiting)
        };
        self.write_or_keep(waiting)
    }

    /// Finished quarters that cannot be written are tried again later.
    fn write_or_keep(&self, waiting: Vec<(i64, Quarter)>) -> Result<()> {
        let result = self.write(&waiting);
        if result.is_err() {
            let mut inner = self.lock();
            let newer = std::mem::replace(&mut inner.waiting, waiting);
            inner.waiting.extend(newer);
            inner.trim();
        }
        result
    }

    /// Writes the current quarter too: it is written again when it ends.
    /// Blocking.
    pub fn flush(&self) -> Result<()> {
        let (waiting, current) = {
            let mut inner = self.lock();
            let current = (inner.start, inner.quarter.clone());
            (std::mem::take(&mut inner.waiting), current)
        };
        self.write_or_keep(waiting)?;
        if current.1 != Quarter::default() {
            self.write(&[current])?;
        }
        Ok(())
    }

    /// Writes whole quarters in the files of their days. Writing one again
    /// replaces it. Blocking.
    pub fn write(&self, quarters: &[(i64, Quarter)]) -> Result<()> {
        let _writer = self.files.lock().unwrap_or_else(|e| e.into_inner());
        let mut days: BTreeMap<Day, Vec<&(i64, Quarter)>> = BTreeMap::new();
        for quarter in quarters {
            days.entry(local_day(quarter.0)).or_default().push(quarter);
        }
        for (day, quarters) in days {
            let detail = self.path(DETAIL, day);
            let mut data = DayData::load(&detail, day).unwrap_or_else(|error| {
                warn!(%error, "damaged statistics replaced");
                DayData::new(day)
            });
            for (start, quarter) in quarters {
                if let Some(index) = quarter_of(day, *start) {
                    data.put(index, quarter);
                }
            }
            data.save(&detail, &self.path(HOURLY, day))?;
        }
        Ok(())
    }

    fn days_of(&self, (name, _): (&str, &str)) -> Result<Vec<Day>> {
        let mut days = Vec::new();
        for entry in fs::read_dir(self.dir.join(name))?.flatten() {
            days.extend(entry.path().file_stem().and_then(|n| parse_iso_date(n.to_str()?)));
        }
        days.sort_unstable();
        Ok(days)
    }

    /// Deletes the details older than the positions and the oldest counters, and
    /// adds up the months whose positions are all gone.
    pub fn purge(&self, today: Day, detail_days: i64) -> Result<()> {
        let recent = today - detail_days as Day;
        let oldest = months_before(today, HOURLY_MONTHS);
        let limits = [(DETAIL, recent), (HOURLY, oldest), (MONTHLY, month_start(oldest))];
        for (kind, limit) in limits {
            for day in self.days_of(kind)?.into_iter().filter(|d| *d < limit) {
                fs::remove_file(self.path(kind, day))?;
            }
        }
        let _writer = self.files.lock().unwrap_or_else(|e| e.into_inner());
        // The month in which `recent` falls is not over for the details.
        let mut months: BTreeMap<Day, Vec<Day>> = BTreeMap::new();
        for day in self.days_of(HOURLY)?.into_iter().filter(|d| *d < month_start(recent)) {
            months.entry(month_start(day)).or_default().push(day);
        }
        months.into_iter().try_for_each(|(month, days)| self.reduce(month, &days))
    }

    /// Can stop anywhere and start again: the days are reduced only once their
    /// month is written.
    fn reduce(&self, month: Day, days: &[Day]) -> Result<()> {
        let mut whole = Vec::new();
        for day in days {
            let path = self.path(HOURLY, *day);
            match Hours::open(&path) {
                Ok(hours) if hours.magic() == WHOLE_DAY => whole.push((path, hours)),
                Ok(_) => {}
                Err(error) => {
                    warn!(day, %error, "damaged statistics deleted");
                    fs::remove_file(path)?;
                }
            }
        }
        if whole.is_empty() {
            return Ok(());
        }
        let (paths, whole): (Vec<PathBuf>, Vec<Hours>) = whole.into_iter().unzip();
        let output = self.path(MONTHLY, month);
        if !output.exists() {
            month::merge(&whole, &output)?;
        }
        paths.iter().zip(&whole).try_for_each(|(path, hours)| month::thin(hours, path))
    }

    /// Counters of the month that starts on this day, once it is reduced.
    pub fn month(&self, start: Day) -> Option<Hours> {
        let path = self.path(MONTHLY, start);
        let open = || Hours::open(&path);
        readable(path.exists().then(open), start)
    }

    /// `None` when nothing was measured on that day.
    pub fn hours(&self, day: Day) -> Option<Hours> {
        let path = self.path(HOURLY, day);
        let open = || Hours::open(&path);
        readable(path.exists().then(open), day)
    }

    /// Recorded steps, and every scheduled time at some stops.
    pub fn stop_times(&self, day: Day, stops: &[String]) -> Option<(u32, Vec<Timed>)> {
        let path = self.path(DETAIL, day);
        let read = || read_stops(&path, day, stops);
        readable(path.exists().then(read), day)
    }
}

/// One damaged file must not hide the rest of a period.
fn readable<T>(result: Option<Result<T>>, day: Day) -> Option<T> {
    result?.inspect_err(|error| warn!(day, %error, "statistics not readable")).ok()
}

#[cfg(test)]
mod tests;
