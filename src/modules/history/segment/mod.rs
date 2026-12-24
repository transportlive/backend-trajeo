//! Index of the recorded positions by place: what makes a question about a
//! circle over a month affordable.
//!
//! A segment covers an hour, or a day made of its hours. The map is cut into
//! tiles of about 1 km; each tile holds the pieces of all the ways that touch
//! it, so a question reads only the tiles under its circle. Ways are made of
//! the same coarse points as the blocks, 30 seconds apart, joined by straight
//! lines.
//!
//! Like the blocks, a segment holds no trip id, no vehicle id and no live
//! handle. `root` names a way by the place where it first appears in the
//! blocks, only so that one bus is not counted twice at a boundary.

mod file;
mod moves;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::os::unix::fs::FileExt;

use anyhow::{Context, Result, ensure};

use super::block::Block;
use super::model::{BLOCK_SECONDS, STEP_SECONDS};
use crate::core::files::decompress;
use crate::modules::vehicles::frame::UNKNOWN_DELAY;
use file::{Writer, read_header};
use moves::{RunBytes, Runs, Spot, by_tile, runs, tile_key, write_points, write_run};

const MAGIC: &[u8; 4] = b"BHZ1";
/// Points are whole cells of 0.001 degree, as in the blocks.
const CELL5: i32 = 100;
/// Cells in a tile: 0.01 by 0.015 degree, about 1.1 km each way.
const TILE_LAT: i32 = 10;
const TILE_LON: i32 = 15;
/// Two points farther apart in time are not joined: nobody knows the way.
const MAX_GAP_STEPS: i64 = 4;
/// Nor are points farther apart than this, in tiles: a wrong position.
const MAX_JUMP_TILES: i32 = 4;
const UNKNOWN_MINUTES: i32 = -600;
const MAX_HEADER: usize = 32 << 20;
const MAX_CHUNK: usize = 64 << 20;

/// Position of a vehicle in the block where it first appears.
pub type Root = u64;

fn root_of(block_start: i64, position: u32) -> Root {
    ((block_start / BLOCK_SECONDS) as u64) << 24 | u64::from(position)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    pub root: Root,
    /// Position in `Header::routes`.
    pub route: u32,
    /// Position in the last block of the segment, if the vehicle is in it.
    pub last: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Slot {
    offset: u64,
    length: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Header {
    /// Start of the first block.
    pub start: i64,
    /// Frames recorded in each block, one bit for each step.
    pub recorded: Vec<u32>,
    pub routes: Vec<String>,
    pub ways: Vec<Way>,
    tiles: BTreeMap<u32, Slot>,
}

impl Header {
    pub fn end(&self) -> i64 {
        self.start + self.recorded.len() as i64 * BLOCK_SECONDS
    }

    /// Roots of the vehicles of the last block, by their position in it.
    pub fn roots(&self) -> HashMap<u32, Root> {
        self.ways.iter().filter_map(|w| Some((w.last?, w.root))).collect()
    }
}

/// What comes just before the first block of a new segment.
#[derive(Default)]
pub struct Before {
    /// The block before, to join its last points to the first new ones.
    pub block: Option<Block>,
    /// Roots of its vehicles, from the segment that holds it.
    pub roots: HashMap<u32, Root>,
}

/// Builds a segment from consecutive blocks. `None` stands for a block that was
/// not recorded, or cannot be read.
pub fn build(start: i64, blocks: &[Option<Block>], before: Before) -> Result<Vec<u8>> {
    let step_of = |time: u32| (i64::from(time) - start).div_euclid(STEP_SECONDS);
    let spot = |time: u32, point: &super::block::Point| Spot {
        step: step_of(time),
        lat: point.lat5.div_euclid(CELL5),
        lon: point.lon5.div_euclid(CELL5),
        delay: if point.delay == UNKNOWN_DELAY {
            UNKNOWN_MINUTES
        } else {
            i32::from(point.delay).div_euclid(60)
        },
    };
    let mut header = Header { start, ..Default::default() };
    let mut routes: HashMap<String, u32> = HashMap::new();
    let mut tracks: Vec<Vec<Spot>> = Vec::new();
    // Last points of the block before, by position in it.
    let mut ends: HashMap<u32, Spot> = HashMap::new();
    for frame in before.block.iter().flat_map(|b| &b.frames) {
        ends.extend(frame.points.iter().map(|p| (p.vehicle, spot(frame.time, p))));
    }
    // Way of each vehicle of the previous block.
    let mut ways: HashMap<u32, u32> = HashMap::new();
    for (index, block) in (0i64..).zip(blocks) {
        let block_start = start + index * BLOCK_SECONDS;
        let Some(block) = block else {
            header.recorded.push(0);
            ways.clear();
            continue;
        };
        let steps = block.frames.iter().map(|f| {
            (i64::from(f.time) - block_start).div_euclid(STEP_SECONDS).clamp(0, 31) as u32
        });
        header.recorded.push(steps.fold(0, |mask, step| mask | 1 << step));
        let mut here: HashMap<u32, u32> = HashMap::with_capacity(block.vehicles.len());
        for (position, vehicle) in (0u32..).zip(&block.vehicles) {
            let known = vehicle.previous.and_then(|p| ways.get(&p).copied());
            let way = known.unwrap_or_else(|| {
                let id = block.routes.get(vehicle.route as usize).map_or("", String::as_str);
                let route = *routes.entry(id.to_owned()).or_insert_with(|| {
                    header.routes.push(id.to_owned());
                    header.routes.len() as u32 - 1
                });
                // Only the first block can follow what is outside this segment.
                let link = vehicle.previous.filter(|_| index == 0);
                let root = link.and_then(|p| before.roots.get(&p).copied());
                let root = root.unwrap_or_else(|| root_of(block_start, position));
                header.ways.push(Way { root, route, last: None });
                tracks.push(link.and_then(|p| ends.get(&p).copied()).into_iter().collect());
                header.ways.len() as u32 - 1
            });
            here.insert(position, way);
        }
        for frame in &block.frames {
            for point in &frame.points {
                if let Some(way) = here.get(&point.vehicle) {
                    tracks[*way as usize].push(spot(frame.time, point));
                }
            }
        }
        ways = here;
    }
    for (position, way) in ways {
        header.ways[way as usize].last = Some(position);
    }

    let mut tiles: BTreeMap<u32, (u32, Vec<u8>)> = BTreeMap::new();
    for (way, track) in (0u32..).zip(&tracks) {
        for (key, piece) in runs(track).iter().flat_map(by_tile) {
            let (last, out) = tiles.entry(key).or_default();
            write_run(out, way, *last, piece[0].step, piece.len() - 1, &write_points(&piece));
            *last = way;
        }
    }
    let mut writer = Writer { header, chunks: Vec::new() };
    for (key, (_, raw)) in tiles {
        writer.tile(key, &raw)?;
    }
    writer.finish()
}

enum Source {
    File(File),
    Memory(Vec<u8>),
}

impl Source {
    fn read(&self, offset: u64, length: usize) -> Result<Vec<u8>> {
        match self {
            Self::File(file) => {
                let mut bytes = vec![0; length];
                file.read_exact_at(&mut bytes, offset)?;
                Ok(bytes)
            }
            Self::Memory(bytes) => {
                let start = usize::try_from(offset)?;
                let part = start.checked_add(length).and_then(|end| bytes.get(start..end));
                Ok(part.context("truncated segment")?.to_vec())
            }
        }
    }
}

pub struct Segment {
    source: Source,
    pub header: Header,
    /// Where the tiles start.
    base: u64,
}

impl Segment {
    pub fn open(file: File) -> Result<Self> {
        Self::from_source(Source::File(file))
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::from_source(Source::Memory(bytes))
    }

    fn from_source(source: Source) -> Result<Self> {
        let first = source.read(0, 8)?;
        ensure!(first.starts_with(MAGIC), "not a history segment");
        let length = u32::from_le_bytes([first[4], first[5], first[6], first[7]]) as usize;
        ensure!(length <= MAX_HEADER, "header too large");
        let head = decompress(&source.read(8, length)?, MAX_HEADER)?;
        let header = read_header(&head).context("damaged history segment")?;
        Ok(Self { source, header, base: 8 + length as u64 })
    }

    /// Reads every part of it.
    pub fn check(&self) -> Result<()> {
        for key in self.header.tiles.keys() {
            let raw = self.tile(*key)?.unwrap_or_default();
            for run in (Runs { input: &raw, way: 0 }) {
                let is_known = (run.way as usize) < self.header.ways.len();
                ensure!(is_known && run.end().is_some(), "damaged history segment");
            }
        }
        Ok(())
    }

    fn tile(&self, key: u32) -> Result<Option<Vec<u8>>> {
        let Some(slot) = self.header.tiles.get(&key) else { return Ok(None) };
        let bytes = self.source.read(self.base + slot.offset, slot.length as usize)?;
        Ok(Some(decompress(&bytes, MAX_CHUNK)?))
    }

    /// Visits each joined pair of points in the tiles that touch an area, until
    /// `visit` returns `false` for the rest of a run. `wanted` chooses the ways.
    /// Returns `false` when `stop` asked to give up.
    pub fn visit(
        &self,
        [south, west, north, east]: [f64; 4],
        wanted: impl Fn(usize) -> bool,
        mut visit: impl FnMut(usize, Moment, Moment) -> bool,
        stop: impl Fn() -> bool,
    ) -> Result<bool> {
        let cell = |degrees: f64| (degrees * 1e5 / f64::from(CELL5)).floor() as i32;
        // A point on the border of the next tile can still touch the area.
        let rows = cell(south).div_euclid(TILE_LAT)..=(cell(north) + 1).div_euclid(TILE_LAT);
        let columns = cell(west).div_euclid(TILE_LON)..=(cell(east) + 1).div_euclid(TILE_LON);
        for row in rows {
            for column in columns.clone() {
                if stop() {
                    return Ok(false);
                }
                let Some(raw) = self.tile(tile_key(row, column))? else { continue };
                for run in (Runs { input: &raw, way: 0 }) {
                    let way = run.way as usize;
                    if way >= self.header.ways.len() || !wanted(way) {
                        continue;
                    }
                    run.walk(|a, b| visit(way, self.moment(a), self.moment(b)))
                        .context("damaged history segment")?;
                }
            }
        }
        Ok(true)
    }

    fn moment(&self, spot: Spot) -> Moment {
        Moment {
            time: self.header.start + spot.step * STEP_SECONDS,
            lat: f64::from(spot.lat * CELL5) / 1e5,
            lon: f64::from(spot.lon * CELL5) / 1e5,
            delay: (spot.delay != UNKNOWN_MINUTES).then_some(spot.delay as i16),
        }
    }
}

/// Where a bus was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub time: i64,
    pub lat: f64,
    pub lon: f64,
    /// Whole minutes.
    pub delay: Option<i16>,
}

/// Joins consecutive segments, one tile at a time so that little memory is
/// needed. What ended before `keep_from` is left out. Returns the start of the
/// new segment with its bytes.
pub fn merge(parts: &[Segment], keep_from: i64) -> Result<(i64, Vec<u8>)> {
    let first = parts.first().context("nothing to join")?;
    let end = parts[parts.len() - 1].header.end();
    let start = first.header.start.max(keep_from - keep_from.rem_euclid(BLOCK_SECONDS)).min(end);
    let mut header = Header { start, ..Default::default() };
    header.recorded = vec![0; ((end - start) / BLOCK_SECONDS) as usize];
    let mut routes: HashMap<&str, u32> = HashMap::new();
    let mut roots: HashMap<Root, u32> = HashMap::new();
    // New number of each way of each part.
    let mut numbers: Vec<Vec<u32>> = Vec::with_capacity(parts.len());
    for part in parts {
        let h = &part.header;
        for (index, mask) in (0i64..).zip(&h.recorded) {
            let block = (h.start + index * BLOCK_SECONDS - start).div_euclid(BLOCK_SECONDS);
            if let Some(slot) = usize::try_from(block).ok().and_then(|b| header.recorded.get_mut(b))
            {
                *slot = *mask;
            }
        }
        let number = |way: &Way| {
            let last = way.last.filter(|_| h.end() == end);
            let number = *roots.entry(way.root).or_insert_with(|| {
                let id = h.routes[way.route as usize].as_str();
                let route = *routes.entry(id).or_insert_with(|| {
                    header.routes.push(id.to_owned());
                    header.routes.len() as u32 - 1
                });
                header.ways.push(Way { root: way.root, route, last: None });
                header.ways.len() as u32 - 1
            });
            header.ways[number as usize].last = last;
            number
        };
        numbers.push(h.ways.iter().map(number).collect());
    }
    let mut keys: Vec<u32> = parts.iter().flat_map(|p| p.header.tiles.keys().copied()).collect();
    keys.sort_unstable();
    keys.dedup();
    let keep_step = (keep_from - start).div_euclid(STEP_SECONDS);
    let mut writer = Writer { header, chunks: Vec::new() };
    for key in keys {
        let mut raws = Vec::with_capacity(parts.len());
        for part in parts {
            raws.push(part.tile(key)?.unwrap_or_default());
        }
        let mut runs: Vec<RunBytes> = Vec::new();
        for ((raw, part), numbers) in raws.iter().zip(parts).zip(&numbers) {
            let shift = (part.header.start - start) / STEP_SECONDS;
            for run in (Runs { input: raw, way: 0 }) {
                let way = *numbers.get(run.way as usize).context("damaged history segment")?;
                let run = RunBytes { way, first: run.first + shift, ..run };
                if run.end().context("damaged history segment")? >= keep_step {
                    runs.push(run);
                }
            }
        }
        // Stable: the runs of one way stay in the order of time.
        runs.sort_by_key(|r| r.way);
        let (mut out, mut last) = (Vec::new(), 0);
        for run in runs {
            write_run(&mut out, run.way, last, run.first, run.moves, run.points);
            last = run.way;
        }
        writer.tile(key, &out)?;
    }
    Ok((start, writer.finish()?))
}
