//! The way of a vehicle as small moves, cut by tile.

use super::{MAX_GAP_STEPS, MAX_JUMP_TILES, TILE_LAT, TILE_LON};
use crate::core::geo::{read_signed, read_varint, write_signed, write_varint};

/// A point: steps since the start of the segment, cells, minutes of delay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spot {
    pub(super) step: i64,
    pub(super) lat: i32,
    pub(super) lon: i32,
    pub(super) delay: i32,
}

impl Spot {
    pub(super) fn tile(self) -> (i32, i32) {
        (self.lat.div_euclid(TILE_LAT), self.lon.div_euclid(TILE_LON))
    }
}

pub(super) fn tile_key(row: i32, column: i32) -> u32 {
    (row as u32 & 0xffff) << 16 | (column as u32 & 0xffff)
}

/// Common moves take one byte: up to 4 cells north or south, 6 east or west, in
/// one step. The next 117 values are the same moves with a new delay.
pub(super) const MOVES: i32 = 9 * 13;

pub(super) const ANY_MOVE: u8 = u8::MAX;

pub(super) fn write_move(out: &mut Vec<u8>, a: Spot, b: Spot) {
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

pub(super) fn read_move(input: &mut &[u8], from: Spot) -> Option<Spot> {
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
pub(super) type Run = Vec<Spot>;

/// Cuts a way where nobody knows it, and drops the points of a standing bus
/// between the first and the last.
pub(super) fn runs(track: &[Spot]) -> Vec<Run> {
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
pub(super) fn by_tile(run: &Run) -> Vec<(u32, Run)> {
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
pub(super) fn write_run(
    out: &mut Vec<u8>,
    way: u32,
    last: u32,
    first: i64,
    moves: usize,
    rest: &[u8],
) {
    write_varint(out, u64::from(way - last));
    write_signed(out, first);
    write_varint(out, moves as u64);
    write_varint(out, rest.len() as u64);
    out.extend_from_slice(rest);
}

/// First point without its step, then the moves.
pub(super) fn write_points(piece: &Run) -> Vec<u8> {
    let mut out = Vec::with_capacity(piece.len() + 6);
    for value in [piece[0].lat, piece[0].lon, piece[0].delay] {
        write_signed(&mut out, value.into());
    }
    piece.windows(2).for_each(|p| write_move(&mut out, p[0], p[1]));
    out
}

pub(super) struct RunBytes<'a> {
    pub(super) way: u32,
    pub(super) first: i64,
    pub(super) moves: usize,
    pub(super) points: &'a [u8],
}

impl RunBytes<'_> {
    /// Calls `visit` with each pair of joined points; a lone point is joined to
    /// itself. Stops when `visit` returns `false`.
    pub(super) fn walk(&self, mut visit: impl FnMut(Spot, Spot) -> bool) -> Option<()> {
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

    pub(super) fn end(&self) -> Option<i64> {
        let mut end = self.first;
        self.walk(|_, b| {
            end = b.step;
            true
        })?;
        Some(end)
    }
}

/// Runs of a tile, in the order of the ways.
pub(super) struct Runs<'a> {
    pub(super) input: &'a [u8],
    pub(super) way: u32,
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
