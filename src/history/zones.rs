//! Passages through a circle, over any part of the history.
//!
//! A passage is one trip that is inside the circle at some time of the period,
//! counted when it first is. The answer never says which trip it was.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use tracing::{info, warn};

use super::block::STEP_SECONDS;
use super::circle::Circle;
use super::recorder::{BLOCK_SECONDS, History};
use super::segment::{Before, Root, Segment, build, merge};

const HOUR_BLOCKS: i64 = 4;
const HOUR: i64 = HOUR_BLOCKS * BLOCK_SECONDS;
const DAY: i64 = 86_400;
/// Recent blocks that a question can read directly. The hourly work normally
/// leaves at most six.
const MAX_LOOSE: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passage {
    /// First instant inside the circle, estimated between two frames.
    pub time: i64,
    /// Position in `Passages::routes`.
    pub route: u32,
    /// Whole minutes.
    pub delay: Option<i16>,
}

#[derive(Debug, Default)]
pub struct Passages {
    pub list: Vec<Passage>,
    pub routes: Vec<String>,
    /// Recorded steps of each block of the period: start and one bit for each.
    pub recorded: Vec<(i64, u32)>,
}

#[derive(Debug)]
pub enum ZoneError {
    /// The client left.
    Stopped,
    /// The index of the recent history is still being written.
    NotReady,
    Failed(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for ZoneError {
    fn from(error: E) -> Self {
        Self::Failed(error.into())
    }
}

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
        write_file(&self.path(start, end), bytes)?;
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

    fn roots_at(&self, end: i64) -> HashMap<u32, Root> {
        let found = self.lock().iter().find(|(_, e)| **e == end).map(|(s, e)| (*s, *e));
        let segment = found.and_then(|(start, end)| self.open_segment(start, end).ok());
        segment.map(|s| s.header.roots()).unwrap_or_default()
    }
}

/// Complete or absent, never half written.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension("tmp");
    let mut file = File::create(&temporary)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.sync_all()?;
    fs::rename(temporary, path)?;
    Ok(())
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
                let parts: Vec<Segment> =
                    list.iter().map(|(s, e)| zones.open_segment(*s, *e)).collect::<Result<_>>()?;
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
mod tests {
    use super::super::block::{Frame, Point, coarsen};
    use super::*;
    use crate::live::frame::{UNKNOWN_BYTE, UNKNOWN_DELAY};

    /// Midnight UTC, on a Wednesday.
    const T: i64 = 20_810 * DAY;

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(11);
            (self.0 >> 33) % limit
        }

        fn unit(&mut self) -> f64 {
            self.below(1_000_000) as f64 / 1e6
        }
    }

    /// Frames of buses that wander, stand still, vanish and come back.
    fn traffic(seed: u64, from: i64, to: i64, skip: impl Fn(i64) -> bool) -> Vec<Frame> {
        let mut random = Random(seed);
        let mut buses: Vec<(u32, f64, f64, f64, f64, i64)> = Vec::new();
        let mut next = 0;
        let mut frames = Vec::new();
        for time in (from..to).step_by(STEP_SECONDS as usize) {
            while buses.len() < 25 {
                next += 1;
                let turn = random.unit() * 6.3;
                let speed = random.unit() * 0.004;
                buses.push((
                    next,
                    50.0 + (random.unit() - 0.5) * 0.08,
                    4.0 + (random.unit() - 0.5) * 0.12,
                    turn.sin() * speed,
                    turn.cos() * speed,
                    time + 300 + random.below(5_000) as i64,
                ));
            }
            let mut frame = Frame { time: time as u32, points: Vec::new() };
            for (id, lat, lon, dy, dx, _) in &mut buses {
                if random.below(4) > 0 {
                    (*lat, *lon) = (*lat + *dy, *lon + *dx);
                }
                if random.below(15) == 0 {
                    continue;
                }
                let delay = match random.below(20) {
                    0 => UNKNOWN_DELAY,
                    n => n as i16 * 60 - 180,
                };
                frame.points.push(Point {
                    vehicle: *id,
                    lat5: (*lat * 1e5) as i32,
                    lon5: (*lon * 1e5) as i32,
                    time: time as u32,
                    delay,
                    bearing: UNKNOWN_BYTE,
                    flags: 0,
                });
            }
            buses.retain(|b| b.5 > time);
            coarsen(&mut frame);
            if !skip(time) {
                frames.push(frame);
            }
        }
        frames
    }

    fn route(vehicle: u32) -> String {
        format!("R{}", vehicle % 7)
    }

    fn import(history: &History, frames: &[Frame]) {
        let start = |f: &Frame| i64::from(f.time) - i64::from(f.time).rem_euclid(BLOCK_SECONDS);
        for block in frames.chunk_by(|a, b| start(a) == start(b)) {
            let ids = block.iter().flat_map(|f| &f.points).map(|p| (p.vehicle, route(p.vehicle)));
            history.import(start(&block[0]), block.to_vec(), ids.collect()).unwrap();
        }
    }

    type Row = (i64, String, Option<i16>);

    /// The same answer without any index: follows each bus second by second.
    fn slowly(frames: &[Frame], c: (f64, f64, f64), from: i64, to: i64) -> Vec<Row> {
        let mut last: HashMap<u32, (i64, f64, f64, i16)> = HashMap::new();
        let mut found: HashMap<(u32, u32), Row> = HashMap::new();
        // Nothing links the buses on both sides of a missing block.
        let (mut part, mut block) = (0, 0);
        for frame in frames {
            let time = i64::from(frame.time);
            part += u32::from(time / BLOCK_SECONDS > block + 1);
            block = time / BLOCK_SECONDS;
            for p in &frame.points {
                let (lat, lon) = (f64::from(p.lat5) / 1e5, f64::from(p.lon5) / 1e5);
                let before = last.insert(p.vehicle, (time, lat, lon, p.delay));
                let before = before.filter(|b| time - b.0 <= 120);
                let (t0, lat0, lon0, d0) = before.unwrap_or((time, lat, lon, p.delay));
                for t in t0.max(from)..=time.min(to) {
                    let share = if time > t0 { (t - t0) as f64 / (time - t0) as f64 } else { 0.0 };
                    let at = (lat0 + (lat - lat0) * share, lon0 + (lon - lon0) * share);
                    let (dy, dx) = (at.0 - c.0, (at.1 - c.1) * c.0.to_radians().cos());
                    let meters = dy.hypot(dx) * 111_195.0;
                    if !found.contains_key(&(p.vehicle, part)) && meters <= c.2 {
                        let minutes = [d0, p.delay].into_iter().find(|d| *d != UNKNOWN_DELAY);
                        found.insert(
                            (p.vehicle, part),
                            (t, route(p.vehicle), minutes.map(|d| d / 60)),
                        );
                    }
                }
            }
        }
        let mut rows: Vec<Row> = found.into_values().collect();
        rows.sort();
        rows
    }

    fn quickly(history: &History, c: (f64, f64, f64), from: i64, to: i64) -> Vec<Row> {
        let circle = Circle::new(c.0, c.1, c.2).unwrap();
        let found = history.passages(&circle, from, to, &[], &AtomicBool::new(false)).unwrap();
        let row = |p: &Passage| (p.time, found.routes[p.route as usize].clone(), p.delay);
        let mut rows: Vec<Row> = found.list.iter().map(row).collect();
        rows.sort();
        rows
    }

    /// Same trips; the exact method finds a bus up to a second earlier, and very
    /// short crossings that fall between two seconds. A bus that stands in the
    /// circle when the period starts has the delay of the moment it stopped, as
    /// the points in between are not kept. An unknown delay is replaced by that
    /// of the next frame.
    fn compare(history: &History, frames: &[Frame], seed: u64) -> usize {
        let mut random = Random(seed);
        let (first, last) = (frames[0].time, frames[frames.len() - 1].time);
        let mut total = 0;
        for _ in 0..40 {
            let c = (
                50.0 + (random.unit() - 0.5) * 0.06,
                4.0 + (random.unit() - 0.5) * 0.09,
                100.0 + random.unit() * random.unit() * 4_900.0,
            );
            let a = i64::from(first) + random.below(u64::from(last - first)) as i64;
            let b = i64::from(first) + random.below(u64::from(last - first)) as i64;
            let (from, to) = (a.min(b), a.max(b));
            let (slow, quick) = (slowly(frames, c, from, to), quickly(history, c, from, to));
            total += slow.len();
            let mut rest = quick.clone();
            for row in &slow {
                let same = |q: &Row| {
                    q.1 == row.1
                        && (q.2 == row.2 || row.0 == from || row.2.is_none())
                        && (0..=1).contains(&(row.0 - q.0))
                };
                let at = rest.iter().position(same);
                assert!(at.is_some(), "missing {row:?} in {c:?} {from}..{to}: {quick:?}");
                rest.remove(at.unwrap());
            }
            assert!(rest.len() <= 1 + slow.len() / 50, "too many: {rest:?} for {slow:?}");
        }
        total
    }

    #[test]
    fn passages_agree_with_a_slow_count_at_every_stage_of_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let history = History::open(dir.path()).unwrap();
        // Two hours before midnight to three after, with an interruption.
        let hole = |t: i64| (T + 1_500..T + 2_700).contains(&t);
        let frames = traffic(5, T - 2 * HOUR, T + 3 * HOUR, hole);
        let (early, late) = frames.split_at(200);
        import(&history, &early[..early.len() - early.len() % 30]);
        assert!(compare(&history, &early[..180], 1) > 100, "blocks only");
        import(&history, &frames[180..]);
        let _ = late;
        let files = || history.zones.list().len();
        assert_eq!(files(), 0);
        let stop = AtomicBool::new(false);
        let circle = Circle::new(50.0, 4.0, 1_000.0).unwrap();
        let all = history.passages(&circle, T - DAY, T + DAY, &[], &stop);
        assert!(matches!(all, Err(ZoneError::NotReady)), "too much to read directly");
        history.index(T - 2 * HOUR).unwrap();
        assert_eq!(files(), 4, "one joined day, then three hours");
        assert!(compare(&history, &frames, 2) > 300, "hours and days");
        history.index(T - 2 * HOUR).unwrap();
        assert_eq!(files(), 4, "nothing left to do");
        // After a restart.
        drop(history);
        let history = History::open(dir.path()).unwrap();
        compare(&history, &frames, 3);
        stop.store(true, Ordering::Relaxed);
        let stopped = history.passages(&circle, T - DAY, T + DAY, &[], &stop);
        assert!(matches!(stopped, Err(ZoneError::Stopped)));
    }

    #[test]
    fn routes_coverage_and_retention() {
        let dir = tempfile::tempdir().unwrap();
        let history = History::open(dir.path()).unwrap();
        let hole = |t: i64| (T + 900..T + 1_800).contains(&t);
        let frames = traffic(9, T, T + 26 * HOUR, hole);
        import(&history, &frames);
        history.index(T).unwrap();
        let circle = Circle::new(50.0, 4.0, 4_000.0).unwrap();
        let go = AtomicBool::new(false);
        let ask =
            |from, to, routes: &[String]| history.passages(&circle, from, to, routes, &go).unwrap();
        let all = ask(T, T + 26 * HOUR, &[]);
        let one = ask(T, T + 26 * HOUR, &["R3".to_owned()]);
        assert_eq!(one.routes, ["R3"]);
        let r3 = all.routes.iter().position(|r| r == "R3").unwrap() as u32;
        assert_eq!(one.list.len(), all.list.iter().filter(|p| p.route == r3).count());
        let steps = |p: &Passages| p.recorded.iter().map(|(_, m)| m.count_ones()).sum::<u32>();
        assert_eq!(steps(&all), 26 * 120 - 30, "fifteen minutes are missing");
        assert_eq!(steps(&ask(T + 60, T + 120, &[])), 3);
        // A question outside the recording.
        assert!(
            ask(T - 500, T - 100, &[]).recorded.is_empty() && ask(T + 9, T, &[]).list.is_empty()
        );

        // Two hours are past retention: the day is cut, the rest is unchanged.
        let limit = T + 2 * HOUR;
        let before = ask(limit + 600, T + 26 * HOUR, &[]);
        history.purge(limit).unwrap();
        history.index(limit).unwrap();
        assert_eq!(history.zones.list()[0].0, limit);
        assert_eq!(ask(limit + 600, T + 26 * HOUR, &[]).list.len(), before.list.len());
        assert!(ask(T, limit - 120, &[]).list.is_empty());
        history.purge(T + 40 * HOUR).unwrap();
        history.index(T + 40 * HOUR).unwrap();
        assert!(history.zones.list().is_empty());
    }

    #[test]
    fn a_damaged_segment_does_not_hide_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let history = History::open(dir.path()).unwrap();
        import(&history, &traffic(3, T, T + 3 * HOUR, |_| false));
        history.index(T).unwrap();
        fs::write(history.zones.path(T, T + HOUR), "damaged").unwrap();
        let circle = Circle::new(50.0, 4.0, 5_000.0).unwrap();
        let found =
            history.passages(&circle, T, T + 3 * HOUR, &[], &AtomicBool::new(false)).unwrap();
        assert!(!found.list.is_empty());
        assert_eq!(found.recorded[0].0, T + HOUR, "the lost hour is not called empty");
    }
}
