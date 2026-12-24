//! Writes the history as the network lives, and answers range requests.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use bytes::{BufMut, Bytes, BytesMut};
use tracing::{info, warn};

pub use super::block::STEP_SECONDS;
use super::block::*;
use super::circle::Circle;
use super::zones::ZoneIndex;
use crate::geo::BBox;
use crate::gtfs::Timetable;
use crate::gtfs::model::NONE;
use crate::live::engine::LiveState;
use crate::live::frame::*;

pub const BLOCK_SECONDS: i64 = 900;
pub const MAX_RANGE: i64 = 1_800;

#[derive(Default)]
struct Current {
    start: i64,
    frames: Vec<Frame>,
    routes: HashMap<u32, String>,
}

struct Inner {
    current: Current,
    journal: Option<File>,
    /// Table positions in the last written block, and its start.
    previous: (i64, HashMap<u32, u32>),
    blocks: BTreeSet<i64>,
    /// First and last frame in the blocks on disk.
    stored: Option<(i64, i64)>,
}

pub struct History {
    dir: PathBuf,
    inner: Mutex<Inner>,
    pub(super) zones: ZoneIndex,
}

fn block_start(time: i64) -> i64 {
    time - time.rem_euclid(BLOCK_SECONDS)
}

impl History {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let mut blocks = BTreeSet::new();
        for day in fs::read_dir(dir)?.flatten().filter(|e| e.path().is_dir()) {
            for file in fs::read_dir(day.path())?.flatten() {
                let name = file.file_name();
                let start: Option<i64> =
                    name.to_str().and_then(|n| n.strip_suffix(".bhb")?.parse().ok());
                blocks.extend(start);
            }
        }
        let history = Self {
            dir: dir.to_owned(),
            zones: ZoneIndex::open(dir.join("zones"))?,
            inner: Mutex::new(Inner {
                current: Current::default(),
                journal: None,
                previous: (0, HashMap::new()),
                blocks,
                stored: None,
            }),
        };
        history.recover()?;
        history.measure(&mut history.lock());
        Ok(history)
    }

    fn journal_path(&self) -> PathBuf {
        self.dir.join("current.journal")
    }

    fn block_path(&self, start: i64) -> PathBuf {
        self.dir.join((start.div_euclid(86_400)).to_string()).join(format!("{start}.bhb"))
    }

    fn recover(&self) -> Result<()> {
        let Ok(bytes) = fs::read(self.journal_path()) else { return Ok(()) };
        let (mut frames, routes) = read_journal(&bytes);
        // A journal of the first version holds exact points.
        let written = frames.clone();
        coarsen_all(&mut frames);
        let exact = written != frames;
        let mut inner = self.lock();
        if let Some(first) = frames.first() {
            let start = block_start(i64::from(first.time));
            // Cut off a torn last entry: what follows it would be unreadable.
            let entries: Vec<u8> = frames.iter().flat_map(|f| journal_entry(f, &routes)).collect();
            if exact {
                let temporary = self.journal_path().with_extension("tmp");
                fs::write(&temporary, &entries)?;
                fs::rename(temporary, self.journal_path())?;
            }
            let journal = OpenOptions::new().append(true).open(self.journal_path())?;
            journal.set_len(entries.len() as u64)?;
            inner.current = Current { start, frames, routes };
            inner.journal = Some(journal);
        }
        Ok(())
    }

    /// Reads again the first and last instants on disk. Blocking.
    fn measure(&self, inner: &mut Inner) {
        let frames = |start: &i64| {
            let bytes = fs::read(self.block_path(*start)).ok()?;
            let frames = decode(&bytes).ok()?.frames;
            Some((i64::from(frames.first()?.time), i64::from(frames.last()?.time)))
        };
        let first = inner.blocks.iter().find_map(frames);
        let last = inner.blocks.iter().rev().find_map(frames);
        inner.stored = first.zip(last).map(|(first, last)| (first.0, last.1));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Adds the state, made coarse, if a step has passed since the last recorded
    /// one. Blocking.
    pub fn record(&self, state: &LiveState) -> Result<()> {
        let time = state.feed_time - state.feed_time.rem_euclid(STEP_SECONDS);
        let mut inner = self.lock();
        let last = inner.current.frames.last().map_or(0, |f| i64::from(f.time));
        // A feed without any bus is recorded too: a quiet night is not a gap.
        if time <= last {
            return Ok(());
        }
        let start = block_start(time);
        if start != inner.current.start {
            self.close(&mut inner)?;
            // After a restart, or in replay, this period may already be on disk.
            if inner.blocks.contains(&start) {
                return Ok(());
            }
            inner.current.start = start;
            let _ = fs::remove_file(self.journal_path());
            let journal = OpenOptions::new().create(true).append(true).open(self.journal_path())?;
            inner.journal = Some(journal);
        }
        let t = &state.timetable;
        let mut points = Vec::with_capacity(state.vehicles.len());
        for vehicle in &state.vehicles {
            inner.current.routes.entry(vehicle.handle).or_insert_with(|| match vehicle.route {
                NONE => String::new(),
                route => t.text(t.routes[route as usize].id).to_owned(),
            });
            points.push(Point {
                vehicle: vehicle.handle,
                lat5: vehicle.lat5,
                lon5: vehicle.lon5,
                time: vehicle.time as u32,
                delay: stored_delay(vehicle.delay),
                bearing: vehicle.bearing.map_or(UNKNOWN_BYTE, |b| (b % 360 / 2) as u8),
                flags: u8::from(vehicle.at_stop) * FLAG_AT_STOP
                    + u8::from(vehicle.stale) * FLAG_STALE,
            });
        }
        let mut frame = Frame { time: time as u32, points };
        coarsen(&mut frame);
        let entry = journal_entry(&frame, &inner.current.routes);
        if let Some(journal) = &mut inner.journal {
            let length = journal.metadata()?.len();
            if let Err(error) = journal.write_all(&entry) {
                // Disk full: remove the part that was written.
                let _ = journal.set_len(length);
                return Err(error.into());
            }
        }
        inner.current.frames.push(frame);
        Ok(())
    }

    /// Writes the current block and starts a new one. After a failure the block
    /// stays in memory and in the journal, for the next attempt.
    fn close(&self, inner: &mut Inner) -> Result<()> {
        let current = &inner.current;
        let start = current.start;
        if current.frames.is_empty() {
            return Ok(());
        }
        let none = HashMap::new();
        let adjacent = inner.previous.0 + BLOCK_SECONDS == start;
        let links = if adjacent { &inner.previous.1 } else { &none };
        let (bytes, positions) = encode(&current.frames, &current.routes, links)?;
        let path = self.block_path(start);
        fs::create_dir_all(path.parent().context("no parent")?)?;
        let temporary = path.with_extension("tmp");
        let mut file = File::create(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, &path)?;
        let times = |f: Option<&Frame>| f.map_or(start, |f| i64::from(f.time));
        let (first, last) = (times(current.frames.first()), times(current.frames.last()));
        let stored = inner.stored.unwrap_or((first, last));
        inner.stored = Some((stored.0.min(first), stored.1.max(last)));
        inner.current = Current::default();
        inner.blocks.insert(start);
        inner.previous = (start, positions);
        inner.journal = None;
        // The journal holds live handles: it must not outlive its block.
        let _ = fs::remove_file(self.journal_path());
        Ok(())
    }

    /// Adds a whole block that comes after the others. `routes` gives the route
    /// id of each vehicle; the numbers of the vehicles are not kept. Blocking.
    pub fn import(
        &self,
        start: i64,
        mut frames: Vec<Frame>,
        routes: HashMap<u32, String>,
    ) -> Result<()> {
        let mut inner = self.lock();
        anyhow::ensure!(inner.current.frames.is_empty(), "a block is being recorded");
        coarsen_all(&mut frames);
        inner.current = Current { start, frames, routes };
        self.close(&mut inner)
    }

    /// Oldest and newest recorded frames.
    pub fn range(&self) -> Option<(i64, i64)> {
        let inner = self.lock();
        let time = |f: &Frame| i64::from(f.time);
        let current = &inner.current.frames;
        let current = current.first().map(time).zip(current.last().map(time));
        match (inner.stored, current) {
            (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
            (a, b) => a.or(b),
        }
    }

    /// Writes again, made coarse, the blocks of the first version. Blocking.
    pub fn migrate(&self) -> Result<usize> {
        let starts: Vec<i64> = self.lock().blocks.iter().copied().collect();
        let mut count = 0;
        // New positions of the vehicles of the block before.
        let mut before: (i64, HashMap<u32, u32>) = (0, HashMap::new());
        for start in starts {
            let path = self.block_path(start);
            let mut magic = [0; 4];
            let read = File::open(&path).and_then(|mut f| f.read_exact(&mut magic));
            if read.is_err() || !is_exact(&magic) {
                continue;
            }
            let Ok(block) = decode(&fs::read(&path)?) else {
                // Unreadable for everyone, yet its points are exact.
                warn!(start, "damaged history block deleted");
                fs::remove_file(&path)?;
                self.lock().blocks.remove(&start);
                continue;
            };
            let adjacent = before.0 + BLOCK_SECONDS == start;
            let (mut routes, mut links) = (HashMap::new(), HashMap::new());
            for (index, vehicle) in (0u32..).zip(&block.vehicles) {
                let route = block.routes.get(vehicle.route as usize).cloned();
                routes.insert(index, route.unwrap_or_default());
                let link = vehicle.previous.filter(|_| adjacent);
                links.extend(link.and_then(|p| before.1.get(&p)).map(|p| (index, *p)));
            }
            let (bytes, positions) = encode(&block.frames, &routes, &links)?;
            let temporary = path.with_extension("tmp");
            fs::write(&temporary, bytes)?;
            fs::rename(temporary, &path)?;
            before = (start, positions);
            count += 1;
        }
        if count > 0 {
            self.measure(&mut self.lock());
            info!(count, "history blocks made coarse");
        }
        Ok(count)
    }

    /// Removes blocks older than the retention period.
    pub fn purge(&self, before: i64) -> Result<usize> {
        let mut inner = self.lock();
        let old: Vec<i64> =
            inner.blocks.iter().copied().take_while(|s| s + BLOCK_SECONDS <= before).collect();
        for start in &old {
            let path = self.block_path(*start);
            match fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
            // Only succeeds when the day directory is empty.
            let _ = path.parent().map(fs::remove_dir);
            inner.blocks.remove(start);
        }
        if !old.is_empty() {
            self.measure(&mut inner);
        }
        Ok(old.len())
    }

    /// Starts of the blocks on disk.
    pub(super) fn block_starts(&self) -> Vec<i64> {
        self.lock().blocks.iter().copied().collect()
    }

    /// Start of the block being recorded.
    pub(super) fn current_start(&self) -> Option<i64> {
        let inner = self.lock();
        (!inner.current.frames.is_empty()).then_some(inner.current.start)
    }

    /// Nothing will be added to the blocks before this instant.
    pub(super) fn closed_until(&self) -> i64 {
        let inner = self.lock();
        let last = inner.blocks.last().map_or(i64::MIN, |b| b + BLOCK_SECONDS);
        if inner.current.frames.is_empty() { last } else { inner.current.start }
    }

    /// One block, being recorded or not.
    pub(super) fn block(&self, start: i64) -> Result<Option<Block>> {
        Ok(self.load(start, start)?.into_iter().find(|(s, _)| *s == start).map(|(_, b)| b))
    }

    fn load(&self, from: i64, to: i64) -> Result<Vec<(i64, Block)>> {
        // `BTreeSet::range` panics on a period that ends before it starts.
        if from > to {
            return Ok(Vec::new());
        }
        let (starts, current) = {
            let inner = self.lock();
            let starts: Vec<i64> = inner.blocks.range(block_start(from)..=to).copied().collect();
            let c = &inner.current;
            let wanted = !c.frames.is_empty() && c.start <= to && c.start + BLOCK_SECONDS > from;
            let current = if wanted {
                let none = HashMap::new();
                let adjacent = inner.previous.0 + BLOCK_SECONDS == c.start;
                let links = if adjacent { &inner.previous.1 } else { &none };
                Some((c.start, encode(&c.frames, &c.routes, links)?.0))
            } else {
                None
            };
            (starts, current)
        };
        let mut blocks = Vec::new();
        for start in starts {
            // One damaged file must not hide the rest of the period.
            match fs::read(self.block_path(start)).map_err(Into::into).and_then(|b| decode(&b)) {
                Ok(block) => blocks.push((start, block)),
                Err(error) => warn!(start, %error, "history block not readable"),
            }
        }
        if let Some((start, bytes)) = current {
            blocks.push((start, decode(&bytes)?));
        }
        Ok(blocks)
    }

    /// Snapshot frames between two instants, each after its length. Blocking.
    pub fn query(&self, timetable: &Timetable, request: &RangeQuery) -> Result<Bytes> {
        let mut out = BytesMut::new();
        // Handles are drawn for this answer only.
        let mut used = HashSet::new();
        let mut before: (i64, Vec<u32>) = (0, Vec::new());
        let mut next_frame = request.from;
        for (start, block) in self.load(request.from, request.to)? {
            let adjacent = before.0 + BLOCK_SECONDS == start;
            let handles: Vec<u32> = block
                .vehicles
                .iter()
                .map(|v| {
                    let linked = v.previous.filter(|_| adjacent);
                    linked.and_then(|p| before.1.get(p as usize).copied()).unwrap_or_else(|| {
                        loop {
                            let candidate = crate::random::random_u32();
                            if used.insert(candidate) {
                                break candidate;
                            }
                        }
                    })
                })
                .collect();
            let routes: Vec<Option<u16>> = block
                .routes
                .iter()
                .map(|id| timetable.find_route(id).and_then(|r| u16::try_from(r).ok()))
                .collect();
            for frame in &block.frames {
                let time = i64::from(frame.time);
                if time > request.to || time < next_frame {
                    continue;
                }
                next_frame = time + request.step.max(1);
                let records: Vec<Record> = frame
                    .points
                    .iter()
                    .filter(|p| {
                        let route = block.vehicles[p.vehicle as usize].route as usize;
                        request.accepts(p, block.routes.get(route).map_or("", String::as_str))
                    })
                    .map(|p| {
                        let route = block.vehicles[p.vehicle as usize].route as usize;
                        VehicleRecord {
                            handle: handles[p.vehicle as usize],
                            lat5: p.lat5,
                            lon5: p.lon5,
                            route: routes.get(route).copied().flatten().unwrap_or(UNKNOWN_ROUTE),
                            delay: (p.delay != UNKNOWN_DELAY).then_some(i32::from(p.delay)),
                            time: p.time,
                            bearing: (p.bearing != UNKNOWN_BYTE)
                                .then_some(u16::from(p.bearing) * 2),
                            speed_kmh: None,
                            crowding: 0,
                            flags: p.flags,
                        }
                        .encode()
                    })
                    .collect();
                let bytes = encode_frame(FrameKind::Snapshot, time, records.iter(), &[]);
                out.put_u32_le(bytes.len() as u32);
                out.put(bytes);
            }
            before = (start, handles);
        }
        Ok(out.freeze())
    }
}

pub struct RangeQuery {
    pub from: i64,
    pub to: i64,
    /// Minimum seconds between two frames.
    pub step: i64,
    pub bbox: Option<BBox>,
    pub circle: Option<Circle>,
    pub routes: Vec<String>,
}

impl RangeQuery {
    fn accepts(&self, point: &Point, route: &str) -> bool {
        let (lat, lon) = (f64::from(point.lat5) / 1e5, f64::from(point.lon5) / 1e5);
        (self.routes.is_empty() || self.routes.iter().any(|r| r == route))
            && self.bbox.is_none_or(|b| b.contains(lat, lon))
            && self.circle.is_none_or(|c| c.contains(lat, lon))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::feed::parse::RawVehicle;
    use crate::geo::Point5;
    use crate::live::engine::Engine;
    use crate::testing::{DAY, line_timetable};

    /// A block boundary, so that tests cross it at will.
    const T: i64 = 1_798_052_400;

    fn vehicle(trip: &str, lon: f64, time: i64) -> RawVehicle {
        RawVehicle {
            trip_id: trip.into(),
            route_id: "R1".into(),
            day: DAY,
            point: Point5::from_degrees(50.0, lon),
            bearing: Some(90),
            speed_kmh: Some(44),
            sequence: None,
            stopped: false,
            time,
        }
    }

    fn record(history: &History, engine: &mut Engine, time: i64) {
        let vehicles = vec![vehicle("1-A", 4.01, time), vehicle("3-A", 4.02, time)];
        engine.set_vehicles(time, vehicles);
        history.record(&engine.refresh(time)).unwrap();
    }

    fn query(from: i64, to: i64) -> RangeQuery {
        RangeQuery { from, to, step: 1, bbox: None, circle: None, routes: vec![] }
    }

    fn frames(mut bytes: Bytes) -> Vec<Bytes> {
        let mut out = Vec::new();
        while !bytes.is_empty() {
            let length = u32::from_le_bytes(bytes.split_to(4)[..].try_into().unwrap());
            out.push(bytes.split_to(length as usize));
        }
        out
    }

    fn handles(frame: &Bytes) -> Vec<[u8; 4]> {
        let mut handles: Vec<[u8; 4]> =
            frame[12..].chunks(24).map(|r| r[..4].try_into().unwrap()).collect();
        handles.sort_unstable();
        handles
    }

    #[test]
    fn range_across_a_block_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let history = History::open(dir.path()).unwrap();
        let t = Arc::new(line_timetable());
        let mut engine = Engine::new(t.clone(), Arc::default());
        for time in [T - 60, T - 30, T, T + 30] {
            record(&history, &mut engine, time);
        }
        record(&history, &mut engine, T + 45); // Same step again: ignored.
        assert_eq!(history.range(), Some((T - 60, T + 30)));

        let first = frames(history.query(&t, &query(T - 60, T + 60)).unwrap());
        assert_eq!(first.len(), 4);
        // Same vehicle, same handle within an answer, on both sides.
        assert_eq!(handles(&first[0]), handles(&first[3]));
        // Speed is never served, and handles change from one answer to the next.
        assert!(first[0][12..].chunks(24).all(|r| r[21] == 255));
        let second = frames(history.query(&t, &query(T - 60, T + 60)).unwrap());
        assert_ne!(handles(&first[0]), handles(&second[0]));
        let live = engine.state().vehicles[0].handle.to_le_bytes();
        assert!(!handles(&first[0]).contains(&live));

        let one = RangeQuery { routes: vec!["R2".into()], ..query(T, T) };
        assert_eq!(frames(history.query(&t, &one).unwrap())[0][2], 1);
        let thin = RangeQuery { step: 60, ..query(T - 60, T + 60) };
        assert_eq!(frames(history.query(&t, &thin).unwrap()).len(), 2);
    }

    #[test]
    fn any_period_can_be_asked() {
        let dir = tempfile::tempdir().unwrap();
        let t = Arc::new(line_timetable());
        let mut engine = Engine::new(t.clone(), Arc::default());
        let history = History::open(dir.path()).unwrap();
        assert_eq!(history.range(), None);
        for time in [T + 120, T + 900] {
            record(&history, &mut engine, time);
        }
        assert_eq!(history.range(), Some((T + 120, T + 900)), "the first frame, not its block");
        let edges = [i64::MIN / 2, -1, 0, T - 5_000, T, T + 899, T + 90_000, i64::MAX / 2];
        for from in edges {
            for to in edges {
                history.query(&t, &query(from, to)).unwrap();
            }
        }
    }

    #[test]
    fn exact_blocks_are_written_again_with_their_links() {
        let dir = tempfile::tempdir().unwrap();
        let t = Arc::new(line_timetable());
        let mut engine = Engine::new(t.clone(), Arc::default());
        let history = History::open(dir.path()).unwrap();
        for time in [T + 870, T + 900, T + 1_800] {
            record(&history, &mut engine, time);
        }
        drop(history);
        // The first version had the same layout under another name.
        let paths = [T, T + 900]
            .map(|s| dir.path().join((s.div_euclid(86_400)).to_string()).join(format!("{s}.bhb")));
        for path in &paths {
            let mut bytes = fs::read(path).unwrap();
            bytes[..4].copy_from_slice(b"BHB1");
            fs::write(path, bytes).unwrap();
        }
        let history = History::open(dir.path()).unwrap();
        assert_eq!(history.migrate().unwrap(), 2);
        assert_eq!(history.migrate().unwrap(), 0);
        assert!(paths.iter().all(|p| fs::read(p).unwrap().starts_with(b"BHB2")));
        let served = frames(history.query(&t, &query(T + 870, T + 900)).unwrap());
        assert_eq!(handles(&served[0]), handles(&served[1]), "still linked");
    }

    #[test]
    fn restart_keeps_the_current_block_then_purge_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let t = Arc::new(line_timetable());
        let mut engine = Engine::new(t.clone(), Arc::default());
        let history = History::open(dir.path()).unwrap();
        record(&history, &mut engine, T);
        drop(history);
        let history = History::open(dir.path()).unwrap();
        record(&history, &mut engine, T + 30);
        assert_eq!(frames(history.query(&t, &query(T, T + 60)).unwrap()).len(), 2);
        record(&history, &mut engine, T + 900);
        assert!(history.block_path(T).exists());
        assert_eq!(history.purge(T + 899).unwrap(), 0);
        assert_eq!(history.purge(T + 900).unwrap(), 1);
        assert!(!history.block_path(T).exists());
        assert_eq!(history.range(), Some((T + 900, T + 900)));
    }

    #[test]
    fn several_days_are_purged_with_their_folders() {
        const DAY_LENGTH: i64 = 86_400;
        let dir = tempfile::tempdir().unwrap();
        let t = Arc::new(line_timetable());
        let mut engine = Engine::new(t.clone(), Arc::default());
        let history = History::open(dir.path()).unwrap();
        for day in 0..5 {
            for offset in [0, 900, 7_200] {
                record(&history, &mut engine, T + day * DAY_LENGTH + offset);
            }
        }
        let files = || -> usize {
            let folders = fs::read_dir(dir.path()).unwrap().flatten();
            folders.filter_map(|f| fs::read_dir(f.path()).ok()).map(Iterator::count).sum()
        };
        assert_eq!(files(), 14, "the last block is still open");
        // Three days and a half are kept.
        let limit = T + DAY_LENGTH + DAY_LENGTH / 2;
        assert_eq!(history.purge(limit).unwrap(), 6);
        assert_eq!((history.purge(limit).unwrap(), files()), (0, 8));
        let kept = Some((T + 2 * DAY_LENGTH, T + 4 * DAY_LENGTH + 7_200));
        assert_eq!(history.range(), kept);
        drop(history);
        let history = History::open(dir.path()).unwrap();
        assert_eq!(history.range(), kept);
        let gone = history.query(&t, &query(T, T + 900)).unwrap();
        assert!(gone.is_empty());
    }

    #[test]
    fn a_failed_write_keeps_the_block_for_the_next_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let t = Arc::new(line_timetable());
        let mut engine = Engine::new(t.clone(), Arc::default());
        let history = History::open(dir.path()).unwrap();
        record(&history, &mut engine, T);
        record(&history, &mut engine, T + 30);
        // The day folder cannot be created: a file is in the way.
        let folder = history.block_path(T).parent().unwrap().to_owned();
        fs::write(&folder, "").unwrap();
        engine.set_vehicles(T + 900, vec![vehicle("1-A", 4.01, T + 900)]);
        assert!(history.record(&engine.refresh(T + 900)).is_err());
        assert_eq!(frames(history.query(&t, &query(T, T + 60)).unwrap()).len(), 2);
        fs::remove_file(&folder).unwrap();
        record(&history, &mut engine, T + 930);
        assert_eq!(frames(history.query(&t, &query(T, T + 60)).unwrap()).len(), 2);
        assert_eq!(frames(history.query(&t, &query(T + 900, T + 960)).unwrap()).len(), 1);
    }

    #[test]
    fn frames_recorded_after_a_torn_journal_survive_the_next_restart() {
        let dir = tempfile::tempdir().unwrap();
        let t = Arc::new(line_timetable());
        let mut engine = Engine::new(t.clone(), Arc::default());
        let history = History::open(dir.path()).unwrap();
        record(&history, &mut engine, T);
        record(&history, &mut engine, T + 30);
        let path = history.journal_path();
        drop(history);
        // The machine stopped in the middle of the second frame.
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, &bytes[..bytes.len() - 5]).unwrap();
        let history = History::open(dir.path()).unwrap();
        record(&history, &mut engine, T + 60);
        record(&history, &mut engine, T + 90);
        drop(history);
        let history = History::open(dir.path()).unwrap();
        assert_eq!(frames(history.query(&t, &query(T, T + 90)).unwrap()).len(), 3);
    }

    #[test]
    fn a_damaged_block_does_not_hide_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let t = Arc::new(line_timetable());
        let mut engine = Engine::new(t.clone(), Arc::default());
        let history = History::open(dir.path()).unwrap();
        for time in [T, T + 900, T + 1_800] {
            record(&history, &mut engine, time);
        }
        fs::write(history.block_path(T), "damaged").unwrap();
        assert_eq!(frames(history.query(&t, &query(T, T + 1_800)).unwrap()).len(), 2);
    }
}
