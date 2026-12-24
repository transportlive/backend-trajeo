//! Reads the text files of an archive, with limits: it comes from outside.

use std::cell::Cell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use anyhow::{Context, Result, ensure};

/// Limits on an archive that was corrupted or made to harm. Each carrier states
/// its own, some way above the size of its largest file.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub file_bytes: u64,
    pub rows: usize,
}

/// A quote that is never closed would load the rest of the file as one row.
const MAX_ROW_BYTES: u64 = 4 << 20;

/// Where the text files come from: an archive, or strings in the tests.
pub trait Source {
    /// Calls `read` with the file, or returns `false` when it does not exist.
    fn open(
        &mut self,
        name: &str,
        read: &mut dyn FnMut(&mut dyn Read) -> Result<()>,
    ) -> Result<bool>;
}

pub struct ZipSource(zip::ZipArchive<BufReader<File>>);

impl ZipSource {
    pub fn new(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        Ok(Self(zip::ZipArchive::new(BufReader::new(file))?))
    }
}

impl Source for ZipSource {
    fn open(
        &mut self,
        name: &str,
        read: &mut dyn FnMut(&mut dyn Read) -> Result<()>,
    ) -> Result<bool> {
        match self.0.by_name(name) {
            Ok(mut file) => read(&mut file).map(|()| true),
            Err(zip::result::ZipError::FileNotFound) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}

impl Source for HashMap<&str, String> {
    fn open(
        &mut self,
        name: &str,
        read: &mut dyn FnMut(&mut dyn Read) -> Result<()>,
    ) -> Result<bool> {
        match self.get(name) {
            Some(text) => read(&mut text.as_bytes()).map(|()| true),
            None => Ok(false),
        }
    }
}

/// Stops with an error instead of reading without end.
struct Capped<'a> {
    input: &'a mut dyn Read,
    left: u64,
    /// Bytes read since the last complete row.
    row: &'a Cell<u64>,
}

impl Read for Capped<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.input.read(buffer)?;
        self.left = self.left.checked_sub(read as u64).ok_or_else(too_large)?;
        self.row.set(self.row.get() + read as u64);
        if self.row.get() > MAX_ROW_BYTES + buffer.len() as u64 {
            Err(too_large())
        } else {
            Ok(read)
        }
    }
}

fn too_large() -> std::io::Error {
    std::io::Error::other("larger than any plausible file")
}

/// A CSV row with columns found by header name: the feed does not follow the
/// usual column order.
pub(super) struct Row<'a> {
    record: &'a csv::ByteRecord,
    columns: &'a [Option<usize>],
}

impl Row<'_> {
    pub(super) fn bytes(&self, column: usize) -> &[u8] {
        self.columns[column].and_then(|i| self.record.get(i)).unwrap_or_default().trim_ascii()
    }

    pub(super) fn text(&self, column: usize) -> Result<&str> {
        Ok(std::str::from_utf8(self.bytes(column))?)
    }

    pub(super) fn number<T: std::str::FromStr>(&self, column: usize) -> Option<T> {
        std::str::from_utf8(self.bytes(column)).ok()?.parse().ok()
    }
}

/// `names` starting with `?` are optional columns.
pub(super) fn read_table(
    (source, limits): (&mut dyn Source, Limits),
    file: &str,
    names: &[&str],
    mut each: impl FnMut(Row) -> Result<()>,
) -> Result<bool> {
    source.open(file, &mut |input| {
        let row = Cell::new(0);
        let input = Capped { input, left: limits.file_bytes, row: &row };
        let mut reader =
            csv::ReaderBuilder::new().buffer_capacity(1 << 20).flexible(true).from_reader(input);
        let headers = reader.byte_headers()?.clone();
        let mut columns = Vec::with_capacity(names.len());
        for name in names {
            let wanted = name.trim_start_matches('?');
            let at = headers.iter().position(|h| {
                h.strip_prefix(b"\xef\xbb\xbf").unwrap_or(h).trim_ascii() == wanted.as_bytes()
            });
            ensure!(at.is_some() || name.starts_with('?'), "{file}: column {wanted} is missing");
            columns.push(at);
        }
        let mut record = csv::ByteRecord::new();
        let mut rows = 0;
        while reader.read_byte_record(&mut record)? {
            row.set(0);
            rows += 1;
            ensure!(rows <= limits.rows, "{file}: too many rows");
            each(Row { record: &record, columns: &columns }).with_context(|| {
                format!("{file}, line {}", record.position().map_or(0, |p| p.line()))
            })?;
        }
        Ok(())
    })
}

pub(super) fn required(found: bool, file: &str) -> Result<()> {
    ensure!(found, "{file} is missing");
    Ok(())
}
