//! When each page last said something new, for the sitemaps: search engines
//! stop reading dates that are not true.
//!
//! One small file: for each page, a hash of what it says and two days.

use std::collections::HashMap;
use std::path::Path;

use crate::core::files::{ReadResult, compress, decompress, intact, present, write_atomic};
use crate::core::time::Day;

const MAGIC: &[u8; 8] = b"NVPAGES1";
const RECORD: usize = 24;
/// Far more pages than the country can have.
const MAX_RECORDS: usize = 200_000;
/// A page that is gone answers "gone" for this long, then "unknown".
const REMEMBERED: Day = 365;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Record {
    hash: u64,
    changed: Day,
    seen: Day,
}

#[derive(Debug, Default)]
pub struct Changes(HashMap<u64, Record>);

impl Changes {
    pub fn read(path: &Path) -> ReadResult<Self> {
        let Some(bytes) = present(std::fs::read(path).map_err(Into::into))? else {
            return Ok(Self::default());
        };
        let bytes = decompress(&bytes, MAX_RECORDS * RECORD + MAGIC.len())?;
        intact(bytes.starts_with(MAGIC), "not a list of pages")?;
        let (records, rest) = bytes[MAGIC.len()..].as_chunks::<RECORD>();
        intact(rest.is_empty(), "incomplete record")?;
        let read = |r: &[u8; RECORD]| {
            let wide = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| r[at + i]));
            let days = wide(16);
            let record =
                Record { hash: wide(8), changed: days as u32 as Day, seen: (days >> 32) as Day };
            (wide(0), record)
        };
        Ok(Self(records.iter().map(read).collect()))
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut bytes = MAGIC.to_vec();
        for (key, r) in self.0.iter().take(MAX_RECORDS) {
            let days = u64::from(r.changed as u32) | u64::from(r.seen as u32) << 32;
            for value in [*key, r.hash, days] {
                bytes.extend(value.to_le_bytes());
            }
        }
        write_atomic(path, &compress(&bytes, 3)?)
    }

    /// Whether this page was already worth reading, in the past year.
    pub fn knows(&self, key: u64) -> bool {
        self.0.contains_key(&key)
    }

    /// Notes what a page says today; gives the day since when it says it. `first`
    /// is the day to give to a page that was not known.
    pub fn note(&mut self, key: u64, hash: u64, first: Day, today: Day) -> Day {
        let record = self.0.entry(key).or_insert(Record { hash, changed: first, seen: today });
        if record.hash != hash {
            *record = Record { hash, changed: today, seen: today };
        }
        record.seen = today;
        record.changed
    }

    /// Pages that were there before today, sorted; forgets the oldest.
    pub fn gone(&mut self, today: Day) -> Vec<u64> {
        self.0.retain(|_, r| today - r.seen <= REMEMBERED);
        let gone = self.0.iter().filter(|(_, r)| r.seen != today);
        let mut gone: Vec<u64> = gone.map(|(key, _)| *key).collect();
        gone.sort_unstable();
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_changes_with_the_content_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pages.bin");
        let mut changes = Changes::read(&path).unwrap();
        assert_eq!(changes.note(1, 10, 95, 100), 95, "the age of the timetable");
        assert_eq!(changes.note(2, 20, 95, 100), 95);
        changes.write(&path).unwrap();
        let mut changes = Changes::read(&path).unwrap();
        assert_eq!(changes.note(1, 10, 101, 101), 95, "nothing new");
        assert_eq!(changes.note(1, 11, 101, 102), 102);
        assert_eq!(changes.gone(102), [2]);
        assert_eq!(changes.gone(100 + REMEMBERED + 1), [1], "the older one is forgotten");
        std::fs::write(&path, b"damaged").unwrap();
        assert!(Changes::read(&path).is_err());
    }
}
