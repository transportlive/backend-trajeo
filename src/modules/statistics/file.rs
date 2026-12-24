//! A read-only file of small groups, so that the figures of one line or stop
//! are read without the rest of the day.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

use crate::carriers::LEGACY;
use crate::core::files::{ReadError, ReadResult, compress, decompress, intact, write_atomic};

const HEAD: usize = 12;
/// Enough for the start of every file: most are opened with a single read.
const FIRST_READ: usize = 4_096;
const MAX_GROUP: usize = 32 << 20;

/// Group of an identifier. Written in files: must never change. The ids of the
/// first carrier had no prefix, and stay in the same group with it.
pub fn group_of(id: &str, groups: usize) -> usize {
    let id = id.strip_prefix(LEGACY).and_then(|rest| rest.strip_prefix(':')).unwrap_or(id);
    let hash = id.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16_777_619));
    (hash ^ hash >> 16) as usize % groups
}

/// The first group is always read with the file.
pub fn write(path: &Path, magic: [u8; 4], groups: &[Vec<u8>]) -> std::io::Result<()> {
    let mut ends = Vec::with_capacity(groups.len() * 4);
    let mut body = Vec::new();
    for group in groups {
        if !group.is_empty() {
            body.extend(compress(group, 6)?);
        }
        ends.extend((body.len() as u32).to_le_bytes());
    }
    let mut out = magic.to_vec();
    out.extend((groups.len() as u32).to_le_bytes());
    out.extend([0; 4]);
    out.extend(ends);
    out.extend(body);
    write_atomic(path, &out)
}

pub struct Groups {
    file: File,
    ends: Vec<u32>,
    pub magic: [u8; 4],
    pub first: Vec<u8>,
}

impl Groups {
    /// Opens a file of one of these kinds.
    pub fn open(path: &Path, kinds: &[[u8; 4]]) -> ReadResult<Self> {
        let file = File::open(path)?;
        let length = file.metadata()?.len() as usize;
        let mut start = vec![0; length.min(FIRST_READ)];
        file.read_exact_at(&mut start, 0)?;
        intact(start.len() >= HEAD, "not a statistics file")?;
        let magic = [start[0], start[1], start[2], start[3]];
        intact(kinds.contains(&magic), "not a statistics file")?;
        let count = u32::from_le_bytes([start[4], start[5], start[6], start[7]]) as usize;
        let table = start.get(HEAD..HEAD + 4 * count.min(FIRST_READ));
        let table = table.ok_or(ReadError::Damaged("truncated"))?;
        let ends: Vec<u32> =
            table.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
        let mut groups = Self { file, ends, magic, first: Vec::new() };
        groups.first = groups.read(0)?;
        Ok(groups)
    }

    /// Empty for a group without anything.
    pub fn read(&self, index: usize) -> ReadResult<Vec<u8>> {
        let end = *self.ends.get(index).ok_or(ReadError::Damaged("no such group"))?;
        let start = if index == 0 { 0 } else { self.ends[index - 1] };
        let length = end.checked_sub(start).map(|n| n as usize);
        let length = length.ok_or(ReadError::Damaged("table"))?;
        if length == 0 {
            return Ok(Vec::new());
        }
        intact(length <= MAX_GROUP, "group too large")?;
        let mut bytes = vec![0; length];
        let base = (HEAD + 4 * self.ends.len()) as u64;
        self.file.read_exact_at(&mut bytes, base + u64::from(start))?;
        decompress(&bytes, MAX_GROUP)
    }
}
