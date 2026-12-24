//! The day in progress: one short record for each quarter of an hour, added at
//! the end of a file. Writing a quarter again replaces it.
//!
//! After a power cut the last record may be incomplete: it is ignored, then
//! overwritten. The others are safe.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Seek, SeekFrom, Write};
use std::path::Path;

use tracing::warn;

use super::container::{decompress, read_size, read_text, write_text};
use super::day::{QUARTER, Quarter};
use crate::core::files::{ReadError, ReadResult, compress};
use crate::core::geo::{read_varint, write_varint};

const MAGIC: &[u8; 4] = b"NSJ1";
const LENGTH: usize = 4;

fn encode(start: i64, quarter: &Quarter) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, start.div_euclid(QUARTER) as u64);
    write_varint(&mut out, quarter.seen.len() as u64);
    for (carrier, mask) in &quarter.seen {
        write_text(&mut out, carrier);
        out.push(*mask);
    }
    write_varint(&mut out, quarter.counts.len() as u64);
    let mut last = 0;
    for ((line, class), count) in &quarter.counts {
        write_varint(&mut out, u64::from(line - last));
        last = *line;
        // Zero = cancelled.
        out.push(class.map_or(0, |class| class + 1));
        write_varint(&mut out, u64::from(*count));
    }
    out
}

fn byte(input: &mut &[u8]) -> Option<u8> {
    let (first, rest) = input.split_first()?;
    *input = rest;
    Some(*first)
}

fn decode(input: &mut &[u8]) -> Option<(i64, Quarter)> {
    let start = i64::try_from(read_varint(input)?).ok()?.checked_mul(QUARTER)?;
    let mut quarter = Quarter::default();
    for _ in 0..read_size(input)? {
        quarter.seen.insert(read_text(input)?, byte(input)?);
    }
    let mut line = 0u32;
    for _ in 0..read_size(input)? {
        line = line.checked_add(u32::try_from(read_varint(input)?).ok()?)?;
        let class = byte(input)?.checked_sub(1);
        if class.is_some_and(|class| usize::from(class) >= super::cell::CLASSES) {
            return None;
        }
        quarter.counts.insert((line, class), u32::try_from(read_varint(input)?).ok()?);
    }
    Some((start, quarter))
}

/// The complete records, and where they end.
fn records(bytes: &[u8]) -> (Vec<&[u8]>, usize) {
    let mut found = Vec::new();
    let mut at = MAGIC.len();
    while let Some(head) = bytes.get(at..at + LENGTH) {
        let length = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let body = at + LENGTH;
        // A lost block of the disk often reads as zeros.
        let Some(record) = bytes.get(body..body + length).filter(|r| !r.is_empty()) else { break };
        found.push(record);
        at = body + length;
    }
    (found, at)
}

/// The quarters of a day. An absent file is an empty day.
pub fn read(path: &Path) -> ReadResult<BTreeMap<i64, Quarter>> {
    let bytes = match std::fs::read(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
        other => other?,
    };
    if bytes.len() < MAGIC.len() {
        // Cut while it was being created.
        return Ok(BTreeMap::new());
    }
    if !bytes.starts_with(MAGIC) {
        return Err(ReadError::Damaged("unknown format"));
    }
    let mut quarters = BTreeMap::new();
    for record in records(&bytes).0 {
        match decompress(record).ok().and_then(|bytes| decode(&mut &bytes[..])) {
            Some((start, quarter)) => _ = quarters.insert(start, quarter),
            None => warn!(file = %path.display(), "a damaged quarter of an hour is ignored"),
        }
    }
    Ok(quarters)
}

/// On success the quarters are on the disk, not only in its cache.
pub fn append(path: &Path, quarters: &[(i64, &Quarter)]) -> std::io::Result<()> {
    let known = match std::fs::read(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        other => other?,
    };
    let mut out = Vec::new();
    let end = if known.starts_with(MAGIC) {
        records(&known).1
    } else {
        out.extend(MAGIC);
        0
    };
    for (start, quarter) in quarters {
        let record = compress(&encode(*start, quarter), 3)?;
        out.extend((record.len() as u32).to_le_bytes());
        out.extend(record);
    }
    let mut file = OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
    file.set_len(end as u64)?;
    file.seek(SeekFrom::Start(end as u64))?;
    file.write_all(&out)?;
    file.sync_all()
}
