//! Sorts more rows than memory should hold: they wait in files, one for each
//! range of keys, and come back one range at a time.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, Write};
use std::path::Path;

use anyhow::{Context, Result};
use bytemuck::Pod;

const RANGES: usize = 16;
const BUFFER: usize = 256 * 1024;

enum Range<T> {
    Memory(Vec<T>),
    Disk(BufWriter<File>),
}

pub(super) struct Spill<T>(Vec<Range<T>>);

impl<T: Pod> Spill<T> {
    /// In files of `dir`, or in memory without it (small archives of the tests).
    pub(super) fn new(dir: Option<&Path>, name: &str) -> Result<Self> {
        let range = |number| -> Result<Range<T>> {
            let Some(dir) = dir else { return Ok(Range::Memory(Vec::new())) };
            let path = dir.join(format!("{name}-{number}.tmp"));
            let mut options = File::options();
            options.read(true).write(true).create(true).truncate(true);
            let file = options.open(&path).with_context(|| format!("cannot write {name}"))?;
            // Without a name, the file goes away with the process.
            std::fs::remove_file(&path)?;
            Ok(Range::Disk(BufWriter::with_capacity(BUFFER, file)))
        };
        Ok(Self((0..RANGES).map(range).collect::<Result<_>>()?))
    }

    pub(super) fn push(&mut self, key: u32, row: T) -> Result<()> {
        match &mut self.0[key as usize % RANGES] {
            Range::Memory(rows) => rows.push(row),
            Range::Disk(file) => file.write_all(bytemuck::bytes_of(&row))?,
        }
        Ok(())
    }

    /// Gives the rows of each range. All those of one key come together.
    pub(super) fn read(self, mut each: impl FnMut(Vec<T>) -> Result<()>) -> Result<()> {
        for range in self.0 {
            let rows = match range {
                Range::Memory(rows) => rows,
                Range::Disk(file) => {
                    let mut file = file.into_inner().map_err(|e| e.into_error())?;
                    let bytes = file.stream_position()? as usize;
                    file.rewind()?;
                    let mut rows = vec![T::zeroed(); bytes / size_of::<T>()];
                    BufReader::new(file).read_exact(bytemuck::cast_slice_mut(&mut rows))?;
                    rows
                }
            };
            each(rows)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_come_back_from_the_disk_and_leave_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut spill = Spill::new(Some(dir.path()), "rows").unwrap();
        for i in 0..100_000u32 {
            spill.push(i % 1_000, [i % 1_000, i]).unwrap();
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        let (mut count, mut keys) = (0, std::collections::HashSet::new());
        spill
            .read(|rows| {
                count += rows.len();
                let here: std::collections::HashSet<u32> = rows.iter().map(|r| r[0]).collect();
                assert!(here.iter().all(|key| keys.insert(*key)), "a key is in one range only");
                Ok(())
            })
            .unwrap();
        assert_eq!((count, keys.len()), (100_000, 1_000));
    }
}
