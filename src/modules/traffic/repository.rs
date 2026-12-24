//! The file of what was learnt: one, replaced whole.

use std::path::{Path, PathBuf};

use anyhow::Result;
use tracing::error;

use super::references::{BINS, Cell, Learnt};
use crate::core::files::{
    ReadError, ReadResult, compress, decompress, intact, present, write_atomic,
};
use crate::core::geo::Point5;

const MAGIC: &[u8; 8] = b"NAVTRF\0\x01";
const RECORD: usize = 4 + 4 + 2 + 2 + 1 + 1 + 2 + BINS;
/// Many times what the country needs.
const MOST_BYTES: usize = 64 * 1024 * 1024;

pub struct File {
    path: PathBuf,
}

fn encode(known: &[Learnt]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(known.len() * RECORD);
    for place in known {
        bytes.extend(place.middle.lat.to_le_bytes());
        bytes.extend(place.middle.lon.to_le_bytes());
        bytes.extend(place.heading.to_le_bytes());
        bytes.extend(place.length.to_le_bytes());
        bytes.extend([place.hour, place.cell.days]);
        bytes.extend(place.cell.last_day.to_le_bytes());
        bytes.extend(place.cell.bins);
    }
    bytes
}

fn decode(record: &[u8; RECORD]) -> Learnt {
    let short = |at: usize| u16::from_le_bytes([record[at], record[at + 1]]);
    let long = |at: usize| i32::from(short(at)) | i32::from(short(at + 2)) << 16;
    let mut bins = [0; BINS];
    bins.copy_from_slice(&record[RECORD - BINS..]);
    Learnt {
        middle: Point5 { lat: long(0), lon: long(4) },
        heading: short(8),
        length: short(10),
        hour: record[12],
        cell: Cell { days: record[13], last_day: short(14), bins },
    }
}

fn read(path: &Path) -> ReadResult<Vec<Learnt>> {
    let bytes = std::fs::read(path)?;
    let content = bytes.strip_prefix(MAGIC).ok_or(ReadError::Damaged("another format"))?;
    let bytes = decompress(content, MOST_BYTES)?;
    let (records, rest) = bytes.as_chunks::<RECORD>();
    intact(rest.is_empty(), "truncated")?;
    Ok(records.iter().map(decode).collect())
}

impl File {
    pub fn new(folder: &Path) -> Self {
        Self { path: folder.join("references.bin") }
    }

    /// What was learnt before. A damaged file is put aside: it will be learnt again.
    pub fn load(&self) -> Result<Vec<Learnt>> {
        match present(read(&self.path)) {
            Ok(known) => Ok(known.unwrap_or_default()),
            Err(ReadError::Damaged(why)) => {
                error!(file = %self.path.display(), why, "usual speeds of the road put aside");
                std::fs::rename(&self.path, self.path.with_extension("damaged"))?;
                Ok(Vec::new())
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, known: &[Learnt]) -> Result<()> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut bytes = MAGIC.to_vec();
        bytes.extend(compress(&encode(known), 9)?);
        Ok(write_atomic(&self.path, &bytes)?)
    }
}
