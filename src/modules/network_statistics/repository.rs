//! The files of the module, and how they are replaced without ever being half
//! written.
//!
//! ```text
//! lines.nst              the lines and their numbers
//! journal/2027-03-05.nsj quarters of an hour of one day, for a few days
//! open/2027-03.nst       month in progress, and its version of the day before
//! months/2027-02.nst     months that are over: written once
//! ```

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use tracing::{error, warn};

use super::block::Block;
use super::container::assemble;
use super::directory::Directory;
use crate::core::files::{ReadError, ReadResult, compress, present, remove, sync_folder};
use crate::core::time::{Day, format_day, month_of, parse_iso_date};

pub struct Files {
    dir: PathBuf,
}

/// After a crash at any point, the old content or the new one: never a mix.
fn replace(path: &Path, bytes: &[u8], keep: Option<&Path>) -> std::io::Result<()> {
    let temporary = path.with_extension("tmp");
    let mut file = File::create(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    if let Some(old) = keep
        && path.exists()
    {
        fs::rename(path, old)?;
    }
    fs::rename(&temporary, path)?;
    sync_folder(path)
}

/// Keeps a damaged file under another name: it may still be studied or repaired.
fn set_aside(path: &Path, why: &ReadError) -> std::io::Result<()> {
    let free = (0..).map(|n| path.with_extension(format!("damaged{n}"))).find(|p| !p.exists());
    error!(file = %path.display(), %why, "network statistics set aside");
    free.map_or(Ok(()), |target| fs::rename(path, target))
}

impl Files {
    pub fn open(dir: &Path) -> std::io::Result<Self> {
        for name in ["journal", "open", "months"] {
            fs::create_dir_all(dir.join(name))?;
        }
        Ok(Self { dir: dir.to_owned() })
    }

    pub fn journal(&self, day: Day) -> PathBuf {
        self.dir.join("journal").join(format!("{}.nsj", format_day(day)))
    }

    pub fn open_month(&self, month: Day) -> PathBuf {
        self.dir.join("open").join(format!("{}.nst", month_of(month)))
    }

    fn day_before(&self, month: Day) -> PathBuf {
        self.open_month(month).with_extension("prev")
    }

    pub fn closed_month(&self, month: Day) -> PathBuf {
        self.dir.join("months").join(format!("{}.nst", month_of(month)))
    }

    pub fn lines(&self) -> PathBuf {
        self.dir.join("lines.nst")
    }

    /// Names in a folder that are dates once `suffix` is added.
    fn dates(&self, folder: &str, extensions: &[&str], suffix: &str) -> std::io::Result<Vec<Day>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(self.dir.join(folder))? {
            let path = entry?.path();
            let known = path.extension().is_some_and(|e| extensions.iter().any(|x| e == *x));
            let stem = path.file_stem().and_then(|stem| stem.to_str());
            if let (true, Some(stem)) = (known, stem) {
                found.extend(parse_iso_date(&format!("{stem}{suffix}")));
            }
        }
        found.sort_unstable();
        found.dedup();
        Ok(found)
    }

    pub fn journal_days(&self) -> std::io::Result<Vec<Day>> {
        self.dates("journal", &["nsj"], "")
    }

    pub fn open_months(&self) -> std::io::Result<Vec<Day>> {
        self.dates("open", &["nst", "prev"], "-01")
    }

    pub fn closed_months(&self) -> std::io::Result<Vec<Day>> {
        self.dates("months", &["nst"], "-01")
    }

    /// The final file, or `None`.
    pub fn read_closed(&self, month: Day) -> ReadResult<Option<Block>> {
        present(Block::open(&self.closed_month(month)))
    }

    /// The month in progress. After a crash between two renames, or when it is
    /// damaged, the version of the day before: the journal still has the rest.
    pub fn read_open(&self, month: Day) -> ReadResult<Option<Block>> {
        for path in [self.open_month(month), self.day_before(month)] {
            match present(Block::open(&path)) {
                Ok(None) => {}
                Err(ReadError::Damaged(_)) => {}
                other => return other,
            }
        }
        Ok(None)
    }

    /// What the reader above passed over. Only for the writer.
    pub fn check_open(&self, month: Day) -> ReadResult<()> {
        for path in [self.open_month(month), self.day_before(month)] {
            if let Err(why @ ReadError::Damaged(_)) = present(whole(&path)) {
                set_aside(&path, &why)?;
            }
        }
        Ok(())
    }

    pub fn write_open(&self, month: Day, bytes: &[u8]) -> std::io::Result<()> {
        replace(&self.open_month(month), bytes, Some(&self.day_before(month)))
    }

    /// The final file first: a crash in between leaves both, and it wins.
    pub fn write_closed(&self, month: Day, bytes: &[u8]) -> std::io::Result<()> {
        replace(&self.closed_month(month), bytes, None)?;
        self.remove_open(month)
    }

    pub fn remove_open(&self, month: Day) -> std::io::Result<()> {
        remove(&self.open_month(month))?;
        remove(&self.day_before(month))
    }

    pub fn remove_journal(&self, day: Day) -> std::io::Result<()> {
        remove(&self.journal(day))
    }

    pub fn write_lines(&self, directory: &Directory) -> std::io::Result<()> {
        replace(&self.lines(), &assemble(&[compress(&directory.write(), 9)?]), None)
    }

    /// The list of lines; when it is damaged, the copy in the newest month that has
    /// a good one. Without any, the lines start again: the server must start.
    pub fn read_lines(&self) -> ReadResult<Directory> {
        let path = self.lines();
        let read =
            |path: &Path| Directory::read(&super::container::Container::open(path)?.read(0)?);
        match present(read(&path)) {
            Ok(Some(directory)) => return Ok(directory),
            Ok(None) => {}
            Err(why @ ReadError::Damaged(_)) => set_aside(&path, &why)?,
            Err(error) => return Err(error),
        }
        for month in self.open_months()?.into_iter().rev() {
            match self.read_open(month)?.map(|block| block.directory()) {
                Some(Ok(directory)) => return Ok(directory),
                None | Some(Err(ReadError::Damaged(_))) => {}
                Some(Err(error)) => return Err(error),
            }
        }
        for month in self.closed_months()?.into_iter().rev() {
            match self.read_closed(month).and_then(|b| b.map(|b| b.directory()).transpose()) {
                Ok(Some(directory)) => return Ok(directory),
                Ok(None) | Err(ReadError::Damaged(_)) => {}
                Err(error) => return Err(error),
            }
        }
        let used = self.numbers_used()?;
        if used > 0 {
            warn!(used, "the names of the lines are lost: they start a new history");
        }
        Ok(Directory::after(used))
    }

    /// One more than the greatest number of a line in any month.
    fn numbers_used(&self) -> ReadResult<usize> {
        let open = self.open_months()?.into_iter().map(|month| self.read_open(month));
        let closed = self.closed_months()?.into_iter().map(|month| self.read_closed(month));
        let mut used = 0;
        for block in open.chain(closed) {
            let block = match block {
                Ok(Some(block)) => block,
                Ok(None) | Err(ReadError::Damaged(_)) => continue,
                Err(error) => return Err(error),
            };
            let lines = (0..block.groups()).filter_map(|group| block.lines(group).ok());
            let last = lines.filter_map(|lines| lines.numbers.last().copied()).max();
            used = used.max(last.map_or(0, |last| last as usize + 1));
        }
        Ok(used)
    }
}

/// Reads every part of a file, hence checks every checksum.
fn whole(path: &Path) -> ReadResult<()> {
    let block = Block::open(path)?;
    block.network()?;
    block.directory()?;
    (0..block.groups()).try_for_each(|group| block.lines(group).map(|_| ()))
}
