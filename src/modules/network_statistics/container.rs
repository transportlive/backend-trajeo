//! A file of compressed parts that are read one by one.
//!
//! `NST1`, number of parts, end of each part, check of these numbers, then the
//! parts: zstd frames with their own checksum. A damaged file is refused, never
//! misread, and never mistaken for a disk that does not answer.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::core::files::{ReadResult, intact};
use crate::core::geo::{read_varint, write_varint};

/// The last character is the format version.
const MAGIC: [u8; 4] = *b"NST1";
const HEAD: usize = 8;
const CHECK: usize = 8;
/// Holds the table and the first part of most files: a single read.
const FIRST_READ: usize = 8_192;
const MAX_PARTS: usize = 4_096;
/// More than any part takes once decompressed.
const MAX_PART: usize = 32 << 20;

/// Reads a part that `compress` made.
pub fn decompress(bytes: &[u8]) -> ReadResult<Vec<u8>> {
    crate::core::files::decompress(bytes, MAX_PART)
}

fn check_of(table: &[u8]) -> [u8; CHECK] {
    let digest = Sha256::digest(table);
    std::array::from_fn(|i| digest[i])
}

/// `parts` are already compressed; an empty one takes no room.
pub fn assemble(parts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend((parts.len() as u32).to_le_bytes());
    let mut end = 0;
    for part in parts {
        end += part.len() as u32;
        out.extend(end.to_le_bytes());
    }
    let check = check_of(&out);
    out.extend(check);
    parts.iter().for_each(|part| out.extend(part));
    out
}

pub struct Container {
    file: File,
    start: Vec<u8>,
    ends: Vec<u32>,
}

impl Container {
    pub fn open(path: &Path) -> ReadResult<Self> {
        let file = File::open(path)?;
        let length = file.metadata()?.len() as usize;
        let mut start = vec![0; length.min(FIRST_READ)];
        file.read_exact_at(&mut start, 0)?;
        intact(start.len() >= HEAD && start.starts_with(&MAGIC), "unknown format")?;
        let count = u32::from_le_bytes([start[4], start[5], start[6], start[7]]) as usize;
        intact(count <= MAX_PARTS, "table")?;
        let body = HEAD + 4 * count + CHECK;
        intact(body <= length, "truncated")?;
        if body > start.len() {
            start.resize(body, 0);
            file.read_exact_at(&mut start, 0)?;
        }
        let (table, check) = start[..body].split_at(body - CHECK);
        intact(check_of(table) == check, "table")?;
        let ends: Vec<u32> =
            table[HEAD..].as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
        intact(ends.is_sorted(), "table")?;
        intact(body + ends.last().map_or(0, |end| *end as usize) == length, "truncated")?;
        Ok(Self { file, start, ends })
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    /// Empty for a part without anything, or beyond the last one.
    pub fn read(&self, index: usize) -> ReadResult<Vec<u8>> {
        let Some(&end) = self.ends.get(index) else { return Ok(Vec::new()) };
        let begin = if index == 0 { 0 } else { self.ends[index - 1] };
        if begin == end {
            return Ok(Vec::new());
        }
        let body = HEAD + 4 * self.ends.len() + CHECK;
        let (from, to) = (body + begin as usize, body + end as usize);
        if let Some(bytes) = self.start.get(from..to) {
            return decompress(bytes);
        }
        let mut bytes = vec![0; to - from];
        self.file.read_exact_at(&mut bytes, from as u64)?;
        decompress(&bytes)
    }
}

pub fn write_text(out: &mut Vec<u8>, text: &str) {
    write_varint(out, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
}

pub fn read_text(input: &mut &[u8]) -> Option<String> {
    let length = read_size(input)?;
    let (text, rest) = input.split_at_checked(length)?;
    *input = rest;
    String::from_utf8(text.to_vec()).ok()
}

pub fn read_size(input: &mut &[u8]) -> Option<usize> {
    usize::try_from(read_varint(input)?).ok()
}
