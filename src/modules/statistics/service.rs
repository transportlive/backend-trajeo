//! Counts while the service runs, and reads the files.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::iter::once;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use anyhow::Result;
use tracing::{error, warn};

use super::day::{
    BLOCK_SECONDS, HOURLY as WHOLE_DAY, Hours, Timed, quarter_of, read_quarter, read_stops,
};
use super::model::{Measure, Quarter};
use super::rebuild::{Source, rebuild};
use crate::core::files::{ReadError, ReadResult, present, remove};
use crate::core::time::{Day, format_day, local_day, month_start, months_before, parse_iso_date};
use crate::modules::history::model::STEP_SECONDS;

/// Hourly statistics are kept this long.
pub const HOURLY_MONTHS: i32 = 25;
/// Finished quarters kept in files of their own before they join their day. The
/// files of a day are written whole: with each quarter, that made hundreds of
/// megabytes a day.
const MAX_PIECES: usize = 8;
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

/// The quarters that are in files of their own, by day.
type Pieces = BTreeMap<Day, BTreeSet<u8>>;

pub struct Stats {
    dir: PathBuf,
    inner: Mutex<Inner>,
    /// One writer at a time. A reader opens all the files of a day at once.
    pieces: RwLock<Pieces>,
}

const DETAIL: (&str, &str) = ("detail", "bsd");
pub(super) const HOURLY: (&str, &str) = ("hourly", "bsh");
/// Named after the first day of the month.
pub(super) const MONTHLY: (&str, &str) = ("monthly", "bsm");

impl Stats {
    /// Continues the quarter that a restart interrupted.
    pub fn open(dir: &Path, now: i64) -> Result<Self> {
        for (name, _) in [DETAIL, HOURLY, MONTHLY] {
            fs::create_dir_all(dir.join(name))?;
        }
        let pieces = RwLock::new(pieces_in(&dir.join(DETAIL.0))?);
        let stats = Self { dir: dir.to_owned(), inner: Mutex::default(), pieces };
        // The service may have stopped between two files.
        stats.join_pieces(|_, _| true)?;
        let start = now - now.rem_euclid(BLOCK_SECONDS);
        let day = local_day(start);
        let path = stats.path(DETAIL, day);
        let quarter = match quarter_of(day, start).map(|index| read_quarter(&path, index)) {
            // Set aside when the next quarter is written.
            Some(Err(error @ ReadError::Damaged(_))) => {
                warn!(%error, "statistics of today not readable");
                Quarter::default()
            }
            // The file may be good: an empty quarter must not replace its own.
            Some(other) => other?,
            None => Quarter::default(),
        };
        *stats.lock() = Inner { start, quarter, waiting: Vec::new() };
        Ok(stats)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn path(&self, (name, extension): (&str, &str), day: Day) -> PathBuf {
        self.dir.join(name).join(format!("{}.{extension}", format_day(day)))
    }

    /// A quarter of a day in progress.
    fn piece(&self, kind: (&str, &str), day: Day, quarter: u8) -> PathBuf {
        self.path(kind, day).with_extension(format!("q{quarter}.{}", kind.1))
    }

    fn reading(&self) -> RwLockReadGuard<'_, Pieces> {
        self.pieces.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn changing(&self) -> RwLockWriteGuard<'_, Pieces> {
        self.pieces.write().unwrap_or_else(PoisonError::into_inner)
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
        if waiting.is_empty() {
            return Ok(());
        }
        self.keep(waiting)?;
        let today = local_day(now);
        self.join_pieces(|day, count| day != today || count >= MAX_PIECES)
    }

    /// Finished quarters that cannot be written are tried again later.
    fn keep(&self, waiting: Vec<(i64, Quarter)>) -> Result<()> {
        let result = self.write_pieces(&waiting);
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
        self.keep(waiting)?;
        if current.1 != Quarter::default() {
            self.write_pieces(&[current])?;
        }
        Ok(())
    }

    /// Writes each quarter in files of its own, next to those of its day. They are
    /// small, whatever the hour.
    fn write_pieces(&self, quarters: &[(i64, Quarter)]) -> Result<()> {
        let mut pieces = self.changing();
        for (start, quarter) in quarters {
            let day = local_day(*start);
            let Some(index) = quarter_of(day, *start) else { continue };
            // A quarter must not be in two places: the counters would add up. This
            // also tells at once when the files of the day cannot be used.
            let is_there = match present(Source::open(&self.path(DETAIL, day))) {
                Err(ReadError::Damaged(_)) => true,
                known => known?.is_some_and(|known| known.has(index)),
            };
            if is_there {
                self.join(&mut pieces, day, &[(index, quarter)])?;
                continue;
            }
            // Before the files: one may be written and not the other.
            pieces.entry(day).or_default().insert(index);
            let (detail, hourly) = (self.piece(DETAIL, day, index), self.piece(HOURLY, day, index));
            rebuild(day, &[Source::new(index, quarter)], &detail, &hourly)?;
        }
        Ok(())
    }

    /// Writes whole quarters in the files of their days. Writing one again
    /// replaces it. Blocking.
    pub fn write(&self, quarters: &[(i64, Quarter)]) -> Result<()> {
        let mut pieces = self.changing();
        let mut days: BTreeMap<Day, Vec<(u8, &Quarter)>> = BTreeMap::new();
        for (start, quarter) in quarters {
            let day = local_day(*start);
            let number = quarter_of(day, *start).map(|index| (index, quarter));
            days.entry(day).or_default().extend(number);
        }
        days.iter().try_for_each(|(day, quarters)| self.join(&mut pieces, *day, quarters))
    }

    /// Joins the pieces of the days for which `is_due` says so, from the day and
    /// the number of its pieces.
    fn join_pieces(&self, is_due: impl Fn(Day, usize) -> bool) -> Result<()> {
        let mut pieces = self.changing();
        let due = pieces.iter().filter(|(day, list)| is_due(**day, list.len()));
        let due: Vec<Day> = due.map(|(day, _)| *day).collect();
        due.into_iter().try_for_each(|day| self.join(&mut pieces, day, &[]))
    }

    /// Writes the files of a day again with its pieces and these quarters, then
    /// deletes the pieces. Can stop anywhere and start again.
    fn join(&self, pieces: &mut Pieces, day: Day, quarters: &[(u8, &Quarter)]) -> Result<()> {
        let (detail, hourly) = (self.path(DETAIL, day), self.path(HOURLY, day));
        let own = pieces.get(&day).cloned().unwrap_or_default();
        let mut sources = Vec::new();
        for path in once(detail.clone()).chain(own.iter().map(|i| self.piece(DETAIL, day, *i))) {
            match present(Source::open(&path).and_then(Source::checked)) {
                Err(error @ ReadError::Damaged(_)) => {
                    set_aside(&path, day, &error)?;
                    if path == detail {
                        // The counters made from it would be replaced by smaller ones.
                        set_aside(&hourly, day, &error)?;
                    }
                }
                source => sources.extend(source?),
            }
        }
        sources.extend(quarters.iter().map(|(index, quarter)| Source::new(*index, quarter)));
        rebuild(day, &sources, &detail, &hourly)?;
        for index in own {
            remove(&self.piece(HOURLY, day, index))?;
            remove(&self.piece(DETAIL, day, index))?;
        }
        pieces.remove(&day);
        Ok(())
    }

    fn days_of(&self, (name, extension): (&str, &str)) -> Result<Vec<Day>> {
        let mut days = Vec::new();
        for entry in fs::read_dir(self.dir.join(name))? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == extension) {
                days.extend(path.file_stem().and_then(|n| parse_iso_date(n.to_str()?)));
            }
        }
        days.sort_unstable();
        Ok(days)
    }

    /// Deletes the details older than the positions and the oldest counters, and
    /// adds up the months whose positions are all gone. One file that resists
    /// does not keep the others.
    pub fn purge(&self, today: Day, detail_days: i64) -> Result<()> {
        let recent = today - detail_days as Day;
        let oldest = months_before(today, HOURLY_MONTHS);
        let limits = [(DETAIL, recent), (HOURLY, oldest), (MONTHLY, month_start(oldest))];
        let mut results = Vec::new();
        for (kind, limit) in limits {
            for day in self.days_of(kind)?.into_iter().filter(|d| *d < limit) {
                results.push(remove(&self.path(kind, day)).map_err(Into::into));
            }
            results.push(self.purge_aside(kind.0, recent));
        }
        let _changing = self.changing();
        // The month in which `recent` falls is not over for the details.
        let mut months: BTreeMap<Day, Vec<Day>> = BTreeMap::new();
        for day in self.days_of(HOURLY)?.into_iter().filter(|d| *d < month_start(recent)) {
            months.entry(month_start(day)).or_default().push(day);
        }
        results.extend(months.iter().map(|(month, days)| self.reduce(*month, days, today)));
        results.into_iter().collect()
    }

    /// Damaged files stay as long as the positions, from the day they were set
    /// aside: counters of single days must not outlive them for years.
    fn purge_aside(&self, folder: &str, limit: Day) -> Result<()> {
        for entry in fs::read_dir(self.dir.join(folder))? {
            let path = entry?.path();
            let extension = path.extension().and_then(|e| e.to_str());
            let since = extension.and_then(|e| parse_iso_date(e.strip_prefix(ASIDE)?));
            if since.is_some_and(|day| day < limit) {
                remove(&path)?;
            }
        }
        Ok(())
    }

    /// Can stop anywhere and start again: the days are reduced only once their
    /// month is written. Damaged days are left out; an error of the disk stops
    /// everything, since the files may be good.
    fn reduce(&self, month: Day, days: &[Day], today: Day) -> Result<()> {
        let mut whole = Vec::new();
        for day in days {
            let path = self.path(HOURLY, *day);
            match Hours::open(&path) {
                Ok(hours) if hours.magic() == WHOLE_DAY => whole.push((path, hours)),
                Ok(_) => {}
                Err(error @ ReadError::Damaged(_)) => set_aside(&path, today, &error)?,
                Err(error) => return Err(error.into()),
            }
        }
        let output = self.path(MONTHLY, month);
        let mut is_checked = false;
        while !whole.is_empty() {
            let (paths, files): (Vec<PathBuf>, Vec<Hours>) = whole.into_iter().unzip();
            let work = || -> ReadResult<()> {
                if !output.try_exists()? {
                    super::month::merge(&files, &output)?;
                }
                paths.iter().zip(&files).try_for_each(|(p, hours)| super::month::thin(hours, p))
            };
            match work() {
                Err(ReadError::Damaged(_)) if !is_checked => {}
                other => return Ok(other?),
            }
            // One of them is damaged further than its first bytes.
            is_checked = true;
            whole = Vec::new();
            for (path, hours) in paths.into_iter().zip(files) {
                match hours.check() {
                    Ok(()) => whole.push((path, hours)),
                    Err(error @ ReadError::Damaged(_)) => set_aside(&path, today, &error)?,
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Ok(())
    }

    /// Counters of the month that starts on this day, once it is reduced.
    pub fn month(&self, start: Day) -> Option<Hours> {
        let path = self.path(MONTHLY, start);
        let open = || Hours::open(&path);
        readable(path.exists().then(open), start)
    }

    /// Reads the files of a day, its own then its pieces, and adds them up.
    fn sum<T>(
        &self,
        kind: (&str, &str),
        day: Day,
        read: impl Fn(&Path) -> ReadResult<T>,
        add: impl FnMut(T, T) -> T,
    ) -> Option<T> {
        let pieces = self.reading();
        let own = pieces.get(&day).into_iter().flatten().map(|i| self.piece(kind, day, *i));
        let files = once(self.path(kind, day)).chain(own);
        files.filter_map(|path| readable(path.exists().then(|| read(&path)), day)).reduce(add)
    }

    /// `None` when nothing was measured on that day.
    pub fn hours(&self, day: Day) -> Option<Hours> {
        self.sum(HOURLY, day, Hours::open, Hours::join)
    }

    /// Recorded steps, and every scheduled time at some stops.
    pub fn stop_times(&self, day: Day, stops: &[String]) -> Option<(u32, Vec<Timed>)> {
        let read = |path: &Path| read_stops(path, day, stops);
        self.sum(DETAIL, day, read, |(steps, mut rows), (more, others)| {
            rows.extend(others);
            (steps + more, rows)
        })
    }
}

/// The pieces that an earlier run left in a folder.
fn pieces_in(folder: &Path) -> std::io::Result<Pieces> {
    let mut found = Pieces::new();
    for entry in fs::read_dir(folder)? {
        let name = entry?.file_name();
        let parts: Vec<&str> = name.to_str().unwrap_or_default().split('.').collect();
        if let [day, quarter, extension] = parts[..]
            && extension == DETAIL.1
            && let Some(day) = parse_iso_date(day)
            && let Some(index) = quarter.strip_prefix('q').and_then(|n| n.parse().ok())
        {
            found.entry(day).or_default().insert(index);
        }
    }
    Ok(found)
}

/// Extension of a damaged file, before the day it was found.
const ASIDE: &str = "damaged-";

/// Keeps a damaged file under another name: it may still be studied or repaired.
fn set_aside(path: &Path, today: Day, why: &ReadError) -> std::io::Result<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    error!(file = %path.display(), %why, "statistics set aside");
    fs::rename(path, path.with_extension(format!("{ASIDE}{}", format_day(today))))
}

/// One damaged file must not hide the rest of a period.
fn readable<T>(result: Option<ReadResult<T>>, day: Day) -> Option<T> {
    result?.inspect_err(|error| warn!(day, %error, "statistics not readable")).ok()
}
