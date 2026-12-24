//! Columnar encoding of a history block.
//!
//! No speed, no trip id and no handle are written. A vehicle is a position in
//! the table of its block; `previous` links it to the block before, only so that
//! it does not blink at the boundary while a request is being served.
//!
//! Points are made coarse before they are written, so that the history does not
//! hold what the live map showed. Blocks of the first version were exact: they
//! are made coarse when read, until they have been written again.

use std::collections::HashMap;

use anyhow::{Context, Result};

use super::model::STEP_SECONDS;
use crate::carriers::qualified;
use crate::core::files::{compress, decompress};
use crate::core::geo::{read_signed, read_varint, write_signed, write_varint};
use crate::modules::vehicles::frame::{FLAG_STALE, UNKNOWN_BYTE, UNKNOWN_DELAY};

const MAGIC: &[u8; 4] = b"BHB2";
/// Same layout, with exact points.
const EXACT_MAGIC: &[u8; 4] = b"BHB1";
const COLUMNS: usize = 7;
const MAX_DECODED: usize = 64 * 1024 * 1024;

/// Positions are multiples of 0.001 degree: about 110 m by 70 m.
const GRID5: i32 = 100;
/// Bearings are multiples of 30 degrees.
const BEARING_STEP: u16 = 30;

/// Removes from a frame what would tie it to the live map. Applying it twice
/// changes nothing.
pub fn coarsen(frame: &mut Frame) {
    frame.time -= frame.time % STEP_SECONDS as u32;
    for point in &mut frame.points {
        point.lat5 = (f64::from(point.lat5) / f64::from(GRID5)).round() as i32 * GRID5;
        point.lon5 = (f64::from(point.lon5) / f64::from(GRID5)).round() as i32 * GRID5;
        point.time = frame.time;
        if point.delay != UNKNOWN_DELAY {
            // Within the range of i16, whose ends are not whole minutes.
            let minutes = (f64::from(point.delay) / 60.0).round().clamp(-546.0, 546.0);
            point.delay = minutes as i16 * 60;
        }
        if point.bearing != UNKNOWN_BYTE {
            let degrees = u16::from(point.bearing) * 2;
            let turned = (degrees + BEARING_STEP / 2) / BEARING_STEP * BEARING_STEP % 360;
            point.bearing = (turned / 2) as u8;
        }
        point.flags &= FLAG_STALE;
    }
}

/// Coarse frames, at most one for each step.
pub fn coarsen_all(frames: &mut Vec<Frame>) {
    frames.iter_mut().for_each(coarsen);
    frames.dedup_by_key(|f| f.time);
}

pub fn is_exact(bytes: &[u8]) -> bool {
    bytes.starts_with(EXACT_MAGIC)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// Vehicle: a live handle in memory, a table position once decoded.
    pub vehicle: u32,
    pub lat5: i32,
    pub lon5: i32,
    pub time: u32,
    pub delay: i16,
    /// Bearing / 2, 255 = unknown.
    pub bearing: u8,
    pub flags: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub time: u32,
    pub points: Vec<Point>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Vehicle {
    /// Position in `Block::routes`.
    pub route: u32,
    /// Position in the table of the previous block.
    pub previous: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub frames: Vec<Frame>,
    pub routes: Vec<String>,
    pub vehicles: Vec<Vehicle>,
}

/// Levels of compression.
const QUICK: i32 = 3;
const SMALL: i32 = 15;

/// Encodes frames whose points still carry live handles. `routes` gives the
/// route id of each handle, `previous` its position in the previous block.
/// Returns the bytes and the new position of each handle.
pub fn encode(
    frames: &[Frame],
    routes: &HashMap<u32, String>,
    previous: &HashMap<u32, u32>,
) -> Result<(Vec<u8>, HashMap<u32, u32>)> {
    encode_at(QUICK, frames, routes, previous)
}

/// The same for a block that stays on the disk: a sixth smaller, some
/// milliseconds longer to write, as quick to read.
pub fn encode_to_keep(
    frames: &[Frame],
    routes: &HashMap<u32, String>,
    previous: &HashMap<u32, u32>,
) -> Result<(Vec<u8>, HashMap<u32, u32>)> {
    encode_at(SMALL, frames, routes, previous)
}

fn encode_at(
    level: i32,
    frames: &[Frame],
    routes: &HashMap<u32, String>,
    previous: &HashMap<u32, u32>,
) -> Result<(Vec<u8>, HashMap<u32, u32>)> {
    let mut positions: HashMap<u32, u32> = HashMap::new();
    let mut order: Vec<u32> = Vec::new();
    let mut tracks: Vec<Vec<(u32, &Point)>> = Vec::new();
    for (index, frame) in frames.iter().enumerate() {
        for point in &frame.points {
            let slot = *positions.entry(point.vehicle).or_insert_with(|| {
                order.push(point.vehicle);
                tracks.push(Vec::new());
                order.len() as u32 - 1
            });
            tracks[slot as usize].push((index as u32, point));
        }
    }

    let mut body = Vec::new();
    write_varint(&mut body, frames.len() as u64);
    let mut last = 0u32;
    for frame in frames {
        write_varint(&mut body, u64::from(frame.time.saturating_sub(last)));
        last = frame.time;
    }
    let mut route_table: Vec<&str> = Vec::new();
    let mut route_index: HashMap<&str, u32> = HashMap::new();
    let mut vehicle_table = Vec::new();
    for (handle, track) in order.iter().zip(&tracks) {
        let id = routes.get(handle).map_or("", String::as_str);
        let route = *route_index.entry(id).or_insert_with(|| {
            route_table.push(id);
            route_table.len() as u32 - 1
        });
        write_varint(&mut vehicle_table, u64::from(route));
        write_varint(&mut vehicle_table, previous.get(handle).map_or(0, |p| u64::from(*p) + 1));
        write_varint(&mut vehicle_table, track.len() as u64);
    }
    write_varint(&mut body, route_table.len() as u64);
    for id in route_table {
        write_varint(&mut body, id.len() as u64);
        body.extend_from_slice(id.as_bytes());
    }
    write_varint(&mut body, order.len() as u64);
    body.extend(vehicle_table);

    // One stream per column: similar values side by side compress better.
    let mut columns: [Vec<u8>; COLUMNS] = Default::default();
    for track in &tracks {
        let mut last = [0i64; COLUMNS];
        for (index, point) in track {
            let values = [
                i64::from(*index),
                i64::from(frames[*index as usize].time) - i64::from(point.time),
                i64::from(point.lat5),
                i64::from(point.lon5),
                i64::from(point.delay),
                i64::from(point.bearing),
                i64::from(point.flags),
            ];
            for ((column, value), last) in columns.iter_mut().zip(values).zip(&mut last) {
                write_signed(column, value - *last);
                *last = value;
            }
        }
    }
    for column in &columns {
        write_varint(&mut body, column.len() as u64);
        body.extend_from_slice(column);
    }

    let mut out = MAGIC.to_vec();
    out.extend(compress(&body, level)?);
    Ok((out, positions))
}

pub fn decode(bytes: &[u8]) -> Result<Block> {
    let exact = is_exact(bytes);
    let compressed = bytes.strip_prefix(if exact { EXACT_MAGIC } else { MAGIC });
    let compressed = compressed.context("not a history block")?;
    let body = decompress(compressed, MAX_DECODED)?;
    let mut block = decode_body(&body).context("damaged history block")?;
    if exact {
        coarsen_all(&mut block.frames);
    }
    Ok(block)
}

fn decode_body(mut input: &[u8]) -> Option<Block> {
    let input = &mut input;
    // Counts are bounded by the data that must follow them.
    let count = |input: &mut &[u8]| {
        let value = read_varint(input)? as usize;
        (value <= input.len()).then_some(value)
    };
    let mut block = Block::default();
    let mut time = 0u32;
    for _ in 0..count(input)? {
        time = time.checked_add(u32::try_from(read_varint(input)?).ok()?)?;
        block.frames.push(Frame { time, points: Vec::new() });
    }
    for _ in 0..count(input)? {
        let length = count(input)?;
        let (id, rest) = input.split_at(length);
        block.routes.push(qualified(String::from_utf8(id.to_vec()).ok()?));
        *input = rest;
    }
    let mut lengths = Vec::new();
    for _ in 0..count(input)? {
        let route = read_varint(input)? as u32;
        let previous = read_varint(input)?.checked_sub(1).map(|p| p as u32);
        lengths.push(read_varint(input)?);
        block.vehicles.push(Vehicle { route, previous });
    }
    let mut columns: [&[u8]; COLUMNS] = [&[]; COLUMNS];
    for column in &mut columns {
        let length = count(input)?;
        (*column, *input) = input.split_at(length);
    }
    for (vehicle, length) in lengths.into_iter().enumerate() {
        let mut values = [0i64; COLUMNS];
        for _ in 0..length {
            for (column, value) in columns.iter_mut().zip(&mut values) {
                *value = value.checked_add(read_signed(column)?)?;
            }
            let [index, age, lat, lon, delay, bearing, flags] = values;
            let frame = block.frames.get_mut(usize::try_from(index).ok()?)?;
            frame.points.push(Point {
                vehicle: vehicle as u32,
                lat5: lat as i32,
                lon5: lon as i32,
                time: (i64::from(frame.time) - age) as u32,
                delay: delay as i16,
                bearing: bearing as u8,
                flags: flags as u8,
            });
        }
    }
    Some(block)
}

/// Journal of the current block: length-prefixed frames, appended as they come,
/// so that a restart loses nothing.
pub fn journal_entry(frame: &Frame, routes: &HashMap<u32, String>) -> Vec<u8> {
    let mut body = Vec::new();
    write_varint(&mut body, u64::from(frame.time));
    write_varint(&mut body, frame.points.len() as u64);
    for point in &frame.points {
        write_varint(&mut body, u64::from(point.vehicle));
        for value in [
            i64::from(point.lat5),
            i64::from(point.lon5),
            i64::from(point.time),
            i64::from(point.delay),
            i64::from(point.bearing),
            i64::from(point.flags),
        ] {
            write_signed(&mut body, value);
        }
        let route = routes.get(&point.vehicle).map_or("", String::as_str);
        write_varint(&mut body, route.len() as u64);
        body.extend_from_slice(route.as_bytes());
    }
    let mut out = (body.len() as u32).to_le_bytes().to_vec();
    out.extend(body);
    out
}

/// Reads complete entries; a truncated last one is ignored.
pub fn read_journal(mut input: &[u8]) -> (Vec<Frame>, HashMap<u32, String>) {
    fn entry(mut body: &[u8], routes: &mut HashMap<u32, String>) -> Option<Frame> {
        let body = &mut body;
        let mut frame = Frame { time: read_varint(body)? as u32, points: Vec::new() };
        for _ in 0..read_varint(body)? {
            let vehicle = read_varint(body)? as u32;
            let mut next = || read_signed(body);
            frame.points.push(Point {
                vehicle,
                lat5: next()? as i32,
                lon5: next()? as i32,
                time: next()? as u32,
                delay: next()? as i16,
                bearing: next()? as u8,
                flags: next()? as u8,
            });
            let length = read_varint(body)? as usize;
            let (route, rest) = body.split_at_checked(length)?;
            routes.insert(vehicle, qualified(String::from_utf8(route.to_vec()).ok()?));
            *body = rest;
        }
        Some(frame)
    }
    let (mut frames, mut routes) = (Vec::new(), HashMap::new());
    while let Some((length, rest)) = input.split_first_chunk::<4>() {
        let Some((body, rest)) = rest.split_at_checked(u32::from_le_bytes(*length) as usize) else {
            break;
        };
        let Some(frame) = entry(body, &mut routes) else { break };
        frames.push(frame);
        input = rest;
    }
    (frames, routes)
}

/// Delay as stored in a point.
pub fn stored_delay(delay: Option<i32>) -> i16 {
    delay.map_or(UNKNOWN_DELAY, |d| d.clamp(-32_767, 32_767) as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(vehicle: u32, step: i32, time: u32) -> Point {
        Point {
            vehicle,
            lat5: 5_050_000 + step * 12,
            lon5: 450_000 - step * 7,
            time: time - 3,
            delay: if step == 1 { UNKNOWN_DELAY } else { 60 * step as i16 },
            bearing: if step == 2 { 255 } else { 45 },
            flags: (step % 2) as u8,
        }
    }

    fn sample() -> (Vec<Frame>, HashMap<u32, String>) {
        let frames = (0..4)
            .map(|i| {
                let time = 1_798_052_400 + 15 * i as u32;
                let mut points = vec![point(900, i, time)];
                if i >= 2 {
                    points.push(point(77, i, time));
                }
                Frame { time, points }
            })
            .collect();
        (frames, HashMap::from([(900, "tec:H1-2".to_owned()), (77, "tec:L5-1".to_owned())]))
    }

    #[test]
    fn round_trip_with_links_between_blocks() {
        let (frames, routes) = sample();
        let (bytes, positions) = encode(&frames, &routes, &HashMap::from([(77, 5)])).unwrap();
        let block = decode(&bytes).unwrap();
        assert_eq!(block.routes, ["tec:H1-2", "tec:L5-1"]);
        assert_eq!(block.vehicles[1], Vehicle { route: 1, previous: Some(5) });
        assert_eq!(block.vehicles[0].previous, None);
        for (original, decoded) in frames.iter().zip(&block.frames) {
            assert_eq!(original.time, decoded.time);
            for (a, b) in original.points.iter().zip(&decoded.points) {
                assert_eq!(positions[&a.vehicle], b.vehicle);
                assert_eq!(Point { vehicle: 0, ..*a }, Point { vehicle: 0, ..*b });
            }
        }
    }

    #[test]
    fn coarse_points_keep_nothing_exact() {
        let mut frame = Frame { time: 1_798_052_447, points: vec![point(1, 3, 1_798_052_447)] };
        frame.points[0].delay = 215;
        coarsen(&mut frame);
        assert_eq!(frame.time, 1_798_052_430);
        let p = frame.points[0];
        assert_eq!((p.lat5, p.lon5, p.time), (5_050_000, 450_000, frame.time));
        assert_eq!((p.delay, p.bearing, p.flags), (240, 45, 0), "minutes, 90 degrees, no stop");
        let mut again = frame.clone();
        coarsen(&mut again);
        assert_eq!(again, frame);
        for (delay, bearing) in [(i16::MAX, 179), (-32_767, 0), (UNKNOWN_DELAY, UNKNOWN_BYTE)] {
            frame.points[0] = Point { delay, bearing, ..p };
            coarsen(&mut frame);
            let once = frame.clone();
            coarsen(&mut frame);
            assert_eq!(once, frame, "{delay} {bearing}");
        }
        assert_eq!((frame.points[0].delay, frame.points[0].bearing), (UNKNOWN_DELAY, UNKNOWN_BYTE));
    }

    #[test]
    fn exact_blocks_are_made_coarse_when_read() {
        let (frames, routes) = sample();
        let (mut bytes, _) = encode(&frames, &routes, &HashMap::new()).unwrap();
        bytes[..4].copy_from_slice(EXACT_MAGIC);
        let block = decode(&bytes).unwrap();
        assert_eq!(block.frames.len(), 2, "four frames in one minute");
        assert!(block.frames.iter().all(|f| i64::from(f.time) % STEP_SECONDS == 0));
        assert!(block.frames.iter().flat_map(|f| &f.points).all(|p| p.lat5 % GRID5 == 0));
    }

    #[test]
    fn blocks_do_not_contain_live_handles() {
        let (mut frames, mut routes) = sample();
        for frame in &mut frames {
            frame.points.retain(|p| p.vehicle == 900);
            frame.points[0].vehicle = 0xDEAD_BEEF;
        }
        routes.insert(0xDEAD_BEEF, "tec:H1-2".into());
        let (a, _) = encode(&frames, &routes, &HashMap::new()).unwrap();
        for frame in &mut frames {
            frame.points[0].vehicle = 1;
        }
        routes.insert(1, "tec:H1-2".into());
        assert_eq!(a, encode(&frames, &routes, &HashMap::new()).unwrap().0);
    }

    #[test]
    fn damaged_blocks_are_errors() {
        let (frames, routes) = sample();
        let (mut bytes, _) = encode(&frames, &routes, &HashMap::new()).unwrap();
        assert!(decode(&bytes[..bytes.len() - 6]).is_err());
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0x55;
        assert!(decode(&bytes).is_err());
        assert!(decode(b"nope").is_err());
    }

    #[test]
    fn journal_survives_a_truncated_end() {
        let (frames, routes) = sample();
        let mut journal: Vec<u8> = Vec::new();
        for frame in &frames {
            journal.extend(journal_entry(frame, &routes));
        }
        assert_eq!(read_journal(&journal), (frames.clone(), routes));
        let (partial, _) = read_journal(&journal[..journal.len() - 5]);
        assert_eq!(partial, frames[..3]);
    }
}
