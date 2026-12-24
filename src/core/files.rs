//! Files of our own: replaced whole, compressed with a checksum, read within
//! limits.

use std::fmt;
use std::fs::{self, File};
use std::io::{BufWriter, ErrorKind, Read, Write};
use std::path::Path;

/// The difference matters: a damaged file can be set aside, while after an error
/// of the disk the file may be good and must not be touched.
#[derive(Debug)]
pub enum ReadError {
    Io(std::io::Error),
    Damaged(&'static str),
}

pub type ReadResult<T> = Result<T, ReadError>;

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Damaged(why) => write!(f, "damaged file: {why}"),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<std::io::Error> for ReadError {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            // The length comes from the file itself: it was cut.
            ErrorKind::UnexpectedEof => Self::Damaged("truncated"),
            _ => Self::Io(error),
        }
    }
}

pub fn intact(condition: bool, why: &'static str) -> ReadResult<()> {
    if condition { Ok(()) } else { Err(ReadError::Damaged(why)) }
}

/// `None` for a file that does not exist.
pub fn present<T>(result: ReadResult<T>) -> ReadResult<Option<T>> {
    match result {
        Err(ReadError::Io(error)) if error.kind() == ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    }
}

pub fn compress(bytes: &[u8], level: i32) -> std::io::Result<Vec<u8>> {
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), level)?;
    encoder.include_checksum(true)?;
    // Knowing the size, neither side takes more memory than needed.
    encoder.set_pledged_src_size(Some(bytes.len() as u64))?;
    encoder.write_all(bytes)?;
    encoder.finish()
}

/// Refuses what is larger than `limit` once decompressed.
pub fn decompress(bytes: &[u8], limit: usize) -> ReadResult<Vec<u8>> {
    let mut out = Vec::new();
    // Everything is in memory: an error here comes from the content.
    let read = zstd::stream::read::Decoder::with_buffer(bytes)
        .and_then(|decoder| decoder.take(limit as u64 + 1).read_to_end(&mut out));
    read.map_err(|_| ReadError::Damaged("unreadable part"))?;
    intact(out.len() <= limit, "too large once decompressed")?;
    Ok(out)
}

/// Complete or absent, never half written, even after a power cut.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, |file| file.write_all(bytes))
}

/// The same for a content written piece by piece.
pub fn write_atomic_with<E: From<std::io::Error>>(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<(), E>,
) -> Result<(), E> {
    let temporary = path.with_extension("tmp");
    let mut file = BufWriter::new(File::create(&temporary)?);
    write(&mut file)?;
    file.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    fs::rename(&temporary, path)?;
    Ok(sync_folder(path)?)
}

/// Bytes that can still be written in a folder.
pub fn free_bytes(folder: &Path) -> std::io::Result<u64> {
    let disk = rustix::fs::statvfs(folder)?;
    Ok(disk.f_bavail.saturating_mul(disk.f_frsize))
}

/// Makes the names in the folder of this file final.
pub fn sync_folder(path: &Path) -> std::io::Result<()> {
    match path.parent().filter(|folder| !folder.as_os_str().is_empty()) {
        Some(folder) => File::open(folder)?.sync_all(),
        None => Ok(()),
    }
}

/// Removes a file that may already be gone.
pub fn remove(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_much_is_refused_and_not_cut() {
        let bytes = compress(&[7; 1_000], 3).unwrap();
        assert_eq!(decompress(&bytes, 1_000).unwrap().len(), 1_000);
        assert!(matches!(decompress(&bytes, 999), Err(ReadError::Damaged(_))));
        assert!(matches!(decompress(&bytes[..8], 1_000), Err(ReadError::Damaged(_))));
    }

    #[test]
    fn a_failed_write_leaves_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin");
        write_atomic(&path, b"old").unwrap();
        let failed = write_atomic_with(&path, |file| {
            file.write_all(b"ne")?;
            Err(std::io::Error::other("the disk is full"))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
}
