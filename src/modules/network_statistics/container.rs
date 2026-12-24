//! A file of compressed parts that are read one by one.
//!
//! `NST1`, number of parts, end of each part, check of these numbers, then the
//! parts: zstd frames with their own checksum. A damaged file is refused, never
//! misread, and never mistaken for a disk that does not answer.

use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::core::geo::{read_varint, write_varint};

/// The last character is the format version.
const MAGIC: [u8; 4] = *b"NST1";
const HEAD: usize = 8;
const CHECK: usize = 8;
/// Holds the table and the first part of most files: a single read.
const FIRST_READ: usize = 8_192;
const MAX_PARTS: usize = 4_096;
/// More than any part takes once decompressed.
const MAX_PART: u64 = 32 << 20;

/// The difference matters: a damaged file is set aside, while after an error of
/// the disk the file may be good and must not be touched.
#[derive(Debug)]
pub enum ReadError {
    Io(std::io::Error),
    Damaged(&'static str),
}

pub type ReadResult<T> = Result<T, ReadError>;

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Damaged(why) => write!(f, "damaged file: {why}"),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<std::io::Error> for ReadError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub fn intact(condition: bool, why: &'static str) -> ReadResult<()> {
    if condition { Ok(()) } else { Err(ReadError::Damaged(why)) }
}

pub fn compress(bytes: &[u8], level: i32) -> std::io::Result<Vec<u8>> {
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), level)?;
    encoder.include_checksum(true)?;
    // Knowing the size, neither side takes more memory than needed.
    encoder.set_pledged_src_size(Some(bytes.len() as u64))?;
    encoder.write_all(bytes)?;
    encoder.finish()
}

pub fn decompress(bytes: &[u8]) -> ReadResult<Vec<u8>> {
    let mut out = Vec::new();
    // Everything is in memory: an error here comes from the content.
    let read = zstd::stream::read::Decoder::with_buffer(bytes)
        .and_then(|decoder| decoder.take(MAX_PART).read_to_end(&mut out));
    read.map_err(|_| ReadError::Damaged("unreadable part"))?;
    Ok(out)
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
