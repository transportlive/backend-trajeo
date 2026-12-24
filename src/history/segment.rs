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

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::os::unix::fs::FileExt;

use anyhow::{Context, Result, ensure};

use super::block::{Block, STEP_SECONDS};
use super::recorder::BLOCK_SECONDS;
use crate::geo::{read_signed, read_varint, write_signed, write_varint};
use crate::live::frame::UNKNOWN_DELAY;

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

/// A point: steps since the start of the segment, cells, minutes of delay.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    step: i64,
    lat: i32,
    lon: i32,
    delay: i32,
}

impl Spot {
    fn tile(self) -> (i32, i32) {
        (self.lat.div_euclid(TILE_LAT), self.lon.div_euclid(TILE_LON))
    }
}

fn tile_key(row: i32, column: i32) -> u32 {
    (row as u32 & 0xffff) << 16 | (column as u32 & 0xffff)
}

/// Common moves take one byte: up to 4 cells north or south, 6 east or west, in
/// one step. The next 117 values are the same moves with a new delay.
const MOVES: i32 = 9 * 13;
const ANY_MOVE: u8 = u8::MAX;

fn write_move(out: &mut Vec<u8>, a: Spot, b: Spot) {
    let (lat, lon) = (b.lat - a.lat, b.lon - a.lon);
    let delay = b.delay - a.delay;
    if b.step - a.step == 1 && lat.abs() <= 4 && lon.abs() <= 6 {
        let code = (lat + 4) * 13 + lon + 6;
        out.push((code + if delay == 0 { 0 } else { MOVES }) as u8);
    } else {
        out.push(ANY_MOVE);
        write_varint(out, (b.step - a.step) as u64);
        write_signed(out, i64::from(lat));
        write_signed(out, i64::from(lon));
        write_signed(out, i64::from(delay));
        return;
    }
    if delay != 0 {
        write_signed(out, i64::from(delay));
    }
}

fn read_move(input: &mut &[u8], from: Spot) -> Option<Spot> {
    let (&code, rest) = input.split_first()?;
    *input = rest;
    let mut to = from;
    if code == ANY_MOVE {
        to.step = to.step.checked_add(i64::try_from(read_varint(input)?).ok()?)?;
        to.lat = to.lat.checked_add(i32::try_from(read_signed(input)?).ok()?)?;
        to.lon = to.lon.checked_add(i32::try_from(read_signed(input)?).ok()?)?;
        to.delay = to.delay.checked_add(i32::try_from(read_signed(input)?).ok()?)?;
        return Some(to);
    }
    let code = i32::from(code);
    let place = code % MOVES;
    to.step += 1;
    to.lat += place / 13 - 4;
    to.lon += place % 13 - 6;
    if code >= MOVES {
        to.delay = to.delay.checked_add(i32::try_from(read_signed(input)?).ok()?)?;
    }
    Some(to)
}

/// Points of one way without a hole.
type Run = Vec<Spot>;

/// Cuts a way where nobody knows it, and drops the points of a standing bus
/// between the first and the last.
fn runs(track: &[Spot]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for &spot in track {
        let joined = runs.last_mut().filter(|run| {
            let last = run[run.len() - 1];
            let ((r1, c1), (r2, c2)) = (last.tile(), spot.tile());
            spot.step - last.step <= MAX_GAP_STEPS
                && (r1 - r2).abs() <= MAX_JUMP_TILES
                && (c1 - c2).abs() <= MAX_JUMP_TILES
        });
        let Some(run) = joined else {
            runs.push(vec![spot]);
            continue;
        };
        let same = |s: &Spot| (s.lat, s.lon) == (spot.lat, spot.lon);
        if let [.., before, last] = run[..]
            && same(&before)
            && same(&last)
        {
            run.pop();
        }
        run.push(spot);
    }
    runs
}

/// Pieces of a run by tile. A step belongs to every tile that it may touch.
fn by_tile(run: &Run) -> Vec<(u32, Run)> {
    if let [only] = run[..] {
        let (row, column) = only.tile();
        return vec![(tile_key(row, column), vec![only])];
    }
    let mut done: Vec<(u32, Run)> = Vec::new();
    let mut open: Vec<(u32, Run)> = Vec::new();
    for pair in run.windows(2) {
        let ((r1, c1), (r2, c2)) = (pair[0].tile(), pair[1].tile());
        let mut next: Vec<(u32, Run)> = Vec::new();
        for row in r1.min(r2)..=r1.max(r2) {
            for column in c1.min(c2)..=c1.max(c2) {
                let key = tile_key(row, column);
                match open.iter().position(|(k, _)| *k == key) {
                    Some(at) => {
                        let (_, mut piece) = open.swap_remove(at);
                        piece.push(pair[1]);
                        next.push((key, piece));
                    }
                    None => next.push((key, pair.to_vec())),
                }
            }
        }
        done.append(&mut open);
        open = next;
    }
    done.append(&mut open);
    done
}

/// `last` is the way of the run before, whose number is written as a difference.
fn write_run(out: &mut Vec<u8>, way: u32, last: u32, first: i64, moves: usize, rest: &[u8]) {
    write_varint(out, u64::from(way - last));
    write_signed(out, first);
    write_varint(out, moves as u64);
    write_varint(out, rest.len() as u64);
    out.extend_from_slice(rest);
}

/// First point without its step, then the moves.
fn write_points(piece: &Run) -> Vec<u8> {
    let mut out = Vec::with_capacity(piece.len() + 6);
    for value in [piece[0].lat, piece[0].lon, piece[0].delay] {
        write_signed(&mut out, value.into());
    }
    piece.windows(2).for_each(|p| write_move(&mut out, p[0], p[1]));
    out
}

struct RunBytes<'a> {
    way: u32,
    first: i64,
    moves: usize,
    points: &'a [u8],
}

impl RunBytes<'_> {
    /// Calls `visit` with each pair of joined points; a lone point is joined to
    /// itself. Stops when `visit` returns `false`.
    fn walk(&self, mut visit: impl FnMut(Spot, Spot) -> bool) -> Option<()> {
        let mut input = self.points;
        let mut cell = || i32::try_from(read_signed(&mut input)?).ok();
        let mut at = Spot { step: self.first, lat: cell()?, lon: cell()?, delay: cell()? };
        if self.moves == 0 {
            visit(at, at);
        }
        for _ in 0..self.moves {
            let next = read_move(&mut input, at)?;
            if !visit(at, next) {
                break;
            }
            at = next;
        }
        Some(())
    }

    fn end(&self) -> Option<i64> {
        let mut end = self.first;
        self.walk(|_, b| {
            end = b.step;
            true
        })?;
        Some(end)
    }
}

/// Runs of a tile, in the order of the ways.
struct Runs<'a> {
    input: &'a [u8],
    way: u32,
}

impl<'a> Iterator for Runs<'a> {
    type Item = RunBytes<'a>;

    fn next(&mut self) -> Option<RunBytes<'a>> {
        let input = &mut self.input;
        self.way = self.way.checked_add(u32::try_from(read_varint(input)?).ok()?)?;
        let first = read_signed(input)?;
        let moves = usize::try_from(read_varint(input)?).ok()?;
        let length = usize::try_from(read_varint(input)?).ok()?;
        let (points, rest) = input.split_at_checked(length)?;
        *input = rest;
        Some(RunBytes { way: self.way, first, moves, points })
    }
}

fn compress(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = zstd::stream::write::Encoder::new(&mut out, 3)?;
    encoder.include_checksum(true)?;
    std::io::Write::write_all(&mut encoder, bytes)?;
    encoder.finish()?;
    Ok(out)
}

fn decompress(bytes: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let reader = zstd::stream::read::Decoder::with_buffer(bytes)?;
    std::io::Read::read_to_end(&mut std::io::Read::take(reader, limit as u64), &mut out)?;
    Ok(out)
}

/// Writes a segment tile by tile.
struct Writer {
    header: Header,
    chunks: Vec<u8>,
}

impl Writer {
    fn tile(&mut self, key: u32, raw: &[u8]) -> Result<()> {
        if raw.is_empty() {
            return Ok(());
        }
        let bytes = compress(raw)?;
        let slot = Slot { offset: self.chunks.len() as u64, length: bytes.len() as u32 };
        self.header.tiles.insert(key, slot);
        self.chunks.extend(bytes);
        Ok(())
    }

    fn finish(self) -> Result<Vec<u8>> {
        let h = &self.header;
        let mut head = Vec::new();
        write_signed(&mut head, h.start);
        write_varint(&mut head, h.recorded.len() as u64);
        h.recorded.iter().for_each(|mask| write_varint(&mut head, u64::from(*mask)));
        write_varint(&mut head, h.routes.len() as u64);
        for route in &h.routes {
            write_varint(&mut head, route.len() as u64);
            head.extend_from_slice(route.as_bytes());
        }
        write_varint(&mut head, h.ways.len() as u64);
        let mut last = 0i64;
        for way in &h.ways {
            write_signed(&mut head, way.root as i64 - last);
            last = way.root as i64;
            write_varint(&mut head, u64::from(way.route));
            write_varint(&mut head, way.last.map_or(0, |p| u64::from(p) + 1));
        }
        write_varint(&mut head, h.tiles.len() as u64);
        let mut last = 0;
        for (key, slot) in &h.tiles {
            write_varint(&mut head, u64::from(key - last));
            last = *key;
            write_varint(&mut head, u64::from(slot.length));
        }
        let head = compress(&head)?;
        let mut out = MAGIC.to_vec();
        out.extend((head.len() as u32).to_le_bytes());
        out.extend(head);
        out.extend(self.chunks);
        Ok(out)
    }
}

fn read_header(bytes: &[u8]) -> Option<Header> {
    let input = &mut &bytes[..];
    let count = |input: &mut &[u8]| {
        let value = usize::try_from(read_varint(input)?).ok()?;
        (value <= input.len()).then_some(value)
    };
    let mut header = Header { start: read_signed(input)?, ..Default::default() };
    for _ in 0..count(input)? {
        header.recorded.push(u32::try_from(read_varint(input)?).ok()?);
    }
    for _ in 0..count(input)? {
        let length = count(input)?;
        let (id, rest) = input.split_at(length);
        header.routes.push(String::from_utf8(id.to_vec()).ok()?);
        *input = rest;
    }
    let mut root = 0i64;
    for _ in 0..count(input)? {
        root = root.checked_add(read_signed(input)?)?;
        let route = u32::try_from(read_varint(input)?).ok()?;
        header.routes.get(route as usize)?;
        let last = read_varint(input)?.checked_sub(1).map(|p| p as u32);
        header.ways.push(Way { root: root as u64, route, last });
    }
    let (mut key, mut offset) = (0u32, 0u64);
    for _ in 0..count(input)? {
        key = key.checked_add(u32::try_from(read_varint(input)?).ok()?)?;
        let length = u32::try_from(read_varint(input)?).ok()?;
        header.tiles.insert(key, Slot { offset, length });
        offset += u64::from(length);
    }
    Some(header)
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

    fn tile(&self, key: u32) -> Result<Option<Vec<u8>>> {
        let Some(slot) = self.header.tiles.get(&key) else { return Ok(None) };
        let bytes = self.source.read(self.base + slot.offset, slot.length as usize)?;
        decompress(&bytes, MAX_CHUNK).map(Some)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_come_back() {
        let mut out = Vec::new();
        let base = Spot { step: -1, lat: 5_000, lon: 400, delay: 3 };
        let mut spots = vec![base];
        for (step, lat, lon, delay) in [
            (1, 4, -6, 0),
            (1, -4, 6, 1),
            (1, 0, 0, -5),
            (3, 0, 0, 0),
            (1, 5, 0, 0),
            (1, 0, 7, -603),
        ] {
            let last = spots[spots.len() - 1];
            spots.push(Spot {
                step: last.step + step,
                lat: last.lat + lat,
                lon: last.lon + lon,
                delay: last.delay + delay,
            });
        }
        write_run(&mut out, 7, 0, base.step, spots.len() - 1, &write_points(&spots));
        let run = Runs { input: &out, way: 0 }.next().unwrap();
        assert_eq!(run.way, 7);
        let mut read = vec![base];
        run.walk(|_, b| {
            read.push(b);
            true
        })
        .unwrap();
        assert_eq!(read, spots);
    }

    #[test]
    fn a_header_comes_back() {
        let header = Header {
            start: 1_797_984_000,
            recorded: vec![0, 0x3fff_ffff, 5],
            routes: vec![String::new(), "R1".into()],
            ways: vec![
                Way { root: root_of(1_797_984_000, 9), route: 1, last: None },
                Way { root: root_of(1_797_983_100, 0), route: 0, last: Some(4) },
            ],
            tiles: BTreeMap::new(),
        };
        let mut writer = Writer { header, chunks: Vec::new() };
        writer.tile(tile_key(500, 266), b"abc").unwrap();
        writer.tile(tile_key(501, 2), b"defg").unwrap();
        let ways = writer.header.ways.clone();
        let segment = Segment::from_bytes(writer.finish().unwrap()).unwrap();
        assert_eq!((segment.header.start, segment.header.ways.clone()), (1_797_984_000, ways));
        assert_eq!(segment.header.recorded, [0, 0x3fff_ffff, 5]);
        assert_eq!(segment.tile(tile_key(501, 2)).unwrap().unwrap(), b"defg");
    }
}
