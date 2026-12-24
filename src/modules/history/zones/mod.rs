//! Passages through a circle, over any part of the history.
//!
//! A passage is one trip that is inside the circle at some time of the period,
//! counted when it first is. The answer never says which trip it was.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use tracing::{error, info, warn};

use super::model::{BLOCK_SECONDS, Passage, Passages, STEP_SECONDS, ZoneError};
use super::recorder::History;
use super::segment::{Before, Root, Segment, build, merge};
use crate::core::circle::Circle;
use crate::core::files::write_atomic;

const HOUR_BLOCKS: i64 = 4;
const HOUR: i64 = HOUR_BLOCKS * BLOCK_SECONDS;
const DAY: i64 = 86_400;
/// Recent blocks that a question can read directly. The hourly work normally
/// leaves at most six.
const MAX_LOOSE: usize = 12;

/// Segments on disk: end of each one by its start.
pub struct ZoneIndex {
    dir: PathBuf,
    segments: Mutex<BTreeMap<i64, i64>>,
}

fn parse_name(name: &str) -> Option<(i64, i64)> {
    let (start, end) = name.strip_suffix(".bhz")?.split_once('-')?;
    let (start, end) = (start.parse().ok()?, end.parse().ok()?);
    (start < end).then_some((start, end))
}

impl ZoneIndex {
    pub fn open(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&dir)?;
        let mut found: Vec<(i64, i64)> = Vec::new();
        for file in fs::read_dir(&dir)?.flatten() {
            found.extend(file.file_name().to_str().and_then(parse_name));
        }
        let index = Self { dir, segments: Mutex::default() };
        // After a crash, the hours of a day may still be there next to it.
        found.sort_unstable_by_key(|(start, end)| (*start, -end));
        let mut covered = i64::MIN;
        for (start, end) in found {
            if end <= covered {
                let _ = fs::remove_file(index.path(start, end));
            } else {
                index.lock().insert(start, end);
                covered = end;
            }
        }
        Ok(index)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<i64, i64>> {
        self.segments.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn path(&self, start: i64, end: i64) -> PathBuf {
        self.dir.join(format!("{start}-{end}.bhz"))
    }

    fn list(&self) -> Vec<(i64, i64)> {
        self.lock().iter().map(|(start, end)| (*start, *end)).collect()
    }

    fn is_covered(&self, block: i64) -> bool {
        self.lock().range(..=block).next_back().is_some_and(|(_, end)| block < *end)
    }

    fn open_segment(&self, start: i64, end: i64) -> Result<Segment> {
        Segment::open(File::open(self.path(start, end))?)
    }

    /// Writes a segment, then forgets those that it replaces.
    fn put(&self, start: i64, end: i64, bytes: &[u8], replaced: &[(i64, i64)]) -> Result<()> {
        write_atomic(&self.path(start, end), bytes)?;
        let mut segments = self.lock();
        for old in replaced {
            segments.remove(&old.0);
            if *old != (start, end) {
                fs::remove_file(self.path(old.0, old.1))?;
            }
        }
        segments.insert(start, end);
        Ok(())
    }

    fn checked(&self, start: i64, end: i64) -> Result<Segment> {
        let segment = self.open_segment(start, end)?;
        segment.check()?;
        Ok(segment)
    }

    /// A disk that does not answer is not a damaged file: it stays.
    fn set_aside(&self, start: i64, end: i64, why: &anyhow::Error) -> Result<()> {
        if let Some(error) = why.downcast_ref::<std::io::Error>()
            && error.kind() != std::io::ErrorKind::NotFound
            && error.kind() != std::io::ErrorKind::UnexpectedEof
        {
            return Ok(());
        }
        error!(start, end, %why, "history segment damaged, set aside");
        let path = self.path(start, end);
        match fs::rename(&path, path.with_extension("damaged")) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        self.lock().remove(&start);
        Ok(())
    }

    fn roots_at(&self, end: i64) -> HashMap<u32, Root> {
        let found = self.lock().iter().find(|(_, e)| **e == end).map(|(s, e)| (*s, *e));
        let segment = found.and_then(|(start, end)| self.open_segment(start, end).ok());
        segment.map(|s| s.header.roots()).unwrap_or_default()
    }
}

impl History {
    fn segment_of(&self, start: i64, count: i64, roots: HashMap<u32, Root>) -> Result<Vec<u8>> {
        let blocks: Vec<_> =
            (0..count).map(|i| self.block(start + i * BLOCK_SECONDS).ok().flatten()).collect();
        let before = Before { block: self.block(start - BLOCK_SECONDS).ok().flatten(), roots };
        build(start, &blocks, before)
    }

    /// Indexes the hours that are over, joins the hours of finished days, and
    /// drops what is older than `before`. Can stop anywhere and start again.
    /// Blocking.
    pub fn index(&self, before: i64) -> Result<()> {
        let zones = &self.zones;
        let started = std::time::Instant::now();
        let mut hours = 0;
        let closed = self.closed_until();
        let starts = self.block_starts();
        for block in starts.iter().filter(|b| **b + BLOCK_SECONDS > before) {
            let hour = block - block.rem_euclid(HOUR);
            if hour + HOUR > closed || zones.is_covered(*block) {
                continue;
            }
            let bytes = self.segment_of(hour, HOUR_BLOCKS, zones.roots_at(hour))?;
            zones.put(hour, hour + HOUR, &bytes, &[])?;
            hours += 1;
        }
        let mut days: BTreeMap<i64, Vec<(i64, i64)>> = BTreeMap::new();
        for (start, end) in zones.list() {
            if end <= before {
                zones.lock().remove(&start);
                fs::remove_file(zones.path(start, end))?;
                continue;
            }
            days.entry(start.div_euclid(DAY)).or_default().push((start, end));
        }
        for (day, list) in days {
            let is_over = (day + 1) * DAY <= closed;
            let is_old = list[0].0 < before - HOUR;
            if (list.len() > 1 && is_over) || (is_old && list[0].1 - list[0].0 > HOUR) {
                let opened: Vec<_> =
                    list.iter().map(|(s, e)| (*s, *e, zones.checked(*s, *e))).collect();
                if opened.iter().any(|(.., segment)| segment.is_err()) {
                    // The next pass joins the others, and indexes again what the film
                    // still holds.
                    for (start, end, segment) in opened {
                        if let Err(error) = segment {
                            zones.set_aside(start, end, &error)?;
                        }
                    }
                    continue;
                }
                let parts: Vec<Segment> =
                    opened.into_iter().filter_map(|(.., segment)| segment.ok()).collect();
                let (start, bytes) = merge(&parts, before)?;
                zones.put(start, list[list.len() - 1].1, &bytes, &list)?;
            }
        }
        if hours > 0 {
            info!(hours, ms = started.elapsed().as_millis() as u64, "history indexed by place");
        }
        Ok(())
    }

    /// Every passage of a period, ends included. Blocking; gives up as soon as
    /// `stop` is set.
    pub fn passages(
        &self,
        circle: &Circle,
        from: i64,
        to: i64,
        routes: &[String],
        stop: &AtomicBool,
    ) -> Result<Passages, ZoneError> {
        let mut scan = Scan {
            circle,
            from,
            to,
            routes,
            stop,
            found: Passages::default(),
            numbers: HashMap::new(),
            counted: HashSet::new(),
            counted_until: i64::MIN,
        };
        if from > to {
            return Ok(scan.found);
        }
        // Opened together, so that files replaced meanwhile stay readable, but
        // read one after the other: a month of decoded trips would take a large
        // part of the memory of the server.
        let mut parts: Vec<(i64, Part)> = Vec::new();
        let mut covered: Vec<(i64, i64)> = Vec::new();
        {
            let segments = self.zones.lock();
            for (start, end) in segments.iter().filter(|(s, e)| **s <= to && **e > from) {
                covered.push((*start, *end));
                match File::open(self.zones.path(*start, *end)) {
                    Ok(file) => parts.push((*start, Part::File(file))),
                    // One damaged file must not hide the rest of the period.
                    Err(error) => warn!(start, %error, "history segment not readable"),
                }
            }
        }
        let is_loose = |b: &i64| {
            *b <= to && b + BLOCK_SECONDS > from && !covered.iter().any(|(s, e)| s <= b && b < e)
        };
        let mut loose: Vec<i64> = self.block_starts();
        loose.extend(self.current_start());
        loose.retain(is_loose);
        loose.sort_unstable();
        loose.dedup();
        if loose.len() > MAX_LOOSE {
            return Err(ZoneError::NotReady);
        }
        for group in loose.chunk_by(|a, b| a + BLOCK_SECONDS == *b) {
            parts.push((group[0], Part::Blocks(group.len() as i64)));
        }
        parts.sort_unstable_by_key(|(start, _)| *start);
        // Trips still on the road at the end of the segment before some blocks.
        let mut roots: (i64, HashMap<u32, Root>) = (i64::MIN, HashMap::new());
        let mut parts = parts.into_iter().peekable();
        while let Some((start, part)) = parts.next() {
            if stop.load(Ordering::Relaxed) {
                return Err(ZoneError::Stopped);
            }
            let segment = match part {
                Part::File(file) => Segment::open(file),
                Part::Blocks(count) => {
                    let known = if roots.0 == start {
                        std::mem::take(&mut roots.1)
                    } else {
                        <_>::default()
                    };
                    self.segment_of(start, count, known).and_then(Segment::from_bytes)
                }
            };
            let result = segment.map_err(ZoneError::Failed).and_then(|segment| {
                if let Some((next, Part::Blocks(_))) = parts.peek()
                    && segment.header.end() == *next
                {
                    roots = (*next, segment.header.roots());
                }
                scan.segment(&segment)
            });
            match result {
                Err(ZoneError::Failed(error)) => {
                    warn!(start, %error, "history segment not readable");
                }
                other => other?,
            }
        }
        Ok(scan.found)
    }
}

/// Something to read for a question.
enum Part {
    File(File),
    /// A number of blocks that no segment holds yet.
    Blocks(i64),
}

struct Scan<'a> {
    circle: &'a Circle,
    from: i64,
    to: i64,
    routes: &'a [String],
    stop: &'a AtomicBool,
    found: Passages,
    numbers: HashMap<String, u32>,
    /// Counted trips still on the road at the end of the last segment.
    counted: HashSet<Root>,
    counted_until: i64,
}

impl Scan<'_> {
    fn segment(&mut self, segment: &Segment) -> Result<(), ZoneError> {
        let h = &segment.header;
        if h.start != self.counted_until {
            self.counted.clear();
        }
        let wanted: Vec<bool> = h
            .routes
            .iter()
            .map(|id| self.routes.is_empty() || self.routes.iter().any(|r| r == id))
            .collect();
        // Earliest instant inside, in seconds with a fraction, and the delay.
        let mut entries: Vec<Option<(f64, Option<i16>)>> = vec![None; h.ways.len()];
        let (from, to) = (self.from as f64, self.to as f64);
        let done = segment.visit(
            self.circle.bounds(),
            |way| wanted[h.ways[way].route as usize] && !self.counted.contains(&h.ways[way].root),
            |way, a, b| {
                let best = &mut entries[way];
                if a.time as f64 > to || best.is_some_and(|(time, _)| time <= a.time as f64) {
                    return false;
                }
                let Some((enter, leave)) = self.circle.crossing((a.lat, a.lon), (b.lat, b.lon))
                else {
                    return true;
                };
                let length = (b.time - a.time) as f64;
                let enter = (a.time as f64 + enter * length).max(from);
                let leave = (a.time as f64 + leave * length).min(to);
                if enter > leave {
                    return true;
                }
                if best.is_none_or(|(time, _)| enter < time) {
                    *best = Some((enter, a.delay.or(b.delay)));
                }
                false
            },
            || self.stop.load(Ordering::Relaxed),
        )?;
        if !done {
            return Err(ZoneError::Stopped);
        }
        let mut still = HashSet::new();
        for (way, entry) in h.ways.iter().zip(entries) {
            let alive = way.last.is_some();
            if let Some((time, delay)) = entry {
                let id = &h.routes[way.route as usize];
                let route = match self.numbers.get(id) {
                    Some(route) => *route,
                    None => {
                        let route = self.found.routes.len() as u32;
                        self.found.routes.push(id.clone());
                        self.numbers.insert(id.clone(), route);
                        route
                    }
                };
                self.found.list.push(Passage { time: time as i64, route, delay });
                if alive {
                    still.insert(way.root);
                }
            } else if alive && self.counted.contains(&way.root) {
                still.insert(way.root);
            }
        }
        self.counted = still;
        self.counted_until = h.end();
        for (index, mask) in (0i64..).zip(&h.recorded) {
            let block = h.start + index * BLOCK_SECONDS;
            let inside = (0..32).filter(|s| mask >> s & 1 == 1).fold(0u32, |kept, step| {
                let time = block + i64::from(step) * STEP_SECONDS;
                kept | u32::from((self.from..=self.to).contains(&time)) << step
            });
            if inside != 0 {
                self.found.recorded.push((block, inside));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
