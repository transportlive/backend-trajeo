//! Binary snapshot of the timetable: the arrays as they are in memory. Little
//! endian only.
//!
//! The timetable of a carrier is one zstd frame with a checksum. The network,
//! which is read all the time, is not compressed: it is used in place, see
//! `array`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use bytemuck::Pod;

use super::array::{Array, Map};
use super::check::check;
use super::model::{Strings, Timetable};
use crate::core::files::write_atomic_with;

/// Also changes when an archive is read in another way: the kept timetables are
/// then built again.
const MAGIC: &[u8; 8] = b"BUSTT\0\0\x06";
/// The same for a file used in place, which starts with this and a digest of the
/// rest. It is made again from the timetables of the carriers.
const MAPPED: &[u8; 8] = b"BUSNT\0\0\x02";
/// Read at a time to check a file; a multiple of 8, see `Digest`.
const PIECE: usize = 1 << 16;
const HEAD: usize = 16;
/// Each array starts at a multiple of this.
const ALIGNMENT: usize = 8;
/// Refuses absurd lengths from a damaged file before allocating.
const MAX_ARRAY_BYTES: u64 = 512 * 1024 * 1024;

/// One field list for both directions, so that they cannot diverge.
trait Codec {
    fn array<T: Pod>(&mut self, values: &mut Array<T>) -> Result<()>;

    fn number<T: Pod>(&mut self, value: &mut T) -> Result<()> {
        let mut one = Array::from(vec![*value]);
        self.array(&mut one)?;
        ensure!(one.len() == 1, "damaged snapshot");
        *value = one[0];
        Ok(())
    }

    fn strings(&mut self, strings: &mut Strings) -> Result<()> {
        self.array(&mut strings.bytes)?;
        self.array(&mut strings.ends)
    }

    fn timetable(&mut self, t: &mut Timetable) -> Result<()> {
        let mut version = Array::from(std::mem::take(&mut t.version).into_bytes());
        self.array(&mut version)?;
        t.version = String::from_utf8(version.to_vec())?;
        self.array(&mut t.parts)?;
        self.number(&mut t.base_day)?;
        self.number(&mut t.day_count)?;
        self.number(&mut t.last_day)?;
        self.strings(&mut t.strings)?;
        self.strings(&mut t.search_names)?;
        self.array(&mut t.names)?;
        self.array(&mut t.routes)?;
        self.array(&mut t.routes_by_id)?;
        self.array(&mut t.stops)?;
        self.array(&mut t.stops_by_id)?;
        self.array(&mut t.children_ends)?;
        self.array(&mut t.children)?;
        self.array(&mut t.patterns)?;
        self.array(&mut t.pattern_stops)?;
        self.array(&mut t.pattern_sequences)?;
        self.array(&mut t.pattern_rules)?;
        self.array(&mut t.pattern_along)?;
        self.array(&mut t.uses_ends)?;
        self.array(&mut t.uses)?;
        self.array(&mut t.trips)?;
        self.array(&mut t.trips_by_id)?;
        self.array(&mut t.suffixes)?;
        self.array(&mut t.arrivals)?;
        self.array(&mut t.departures)?;
        self.array(&mut t.service_bits)?;
        self.array(&mut t.shape_ends)?;
        self.array(&mut t.shape_bytes)?;
        self.array(&mut t.transfer_ends)?;
        self.array(&mut t.transfers)
    }
}

struct Writer<W>(W);

impl<W: Write> Codec for Writer<W> {
    fn array<T: Pod>(&mut self, values: &mut Array<T>) -> Result<()> {
        self.0.write_all(&(values.len() as u64).to_le_bytes())?;
        self.0.write_all(bytemuck::cast_slice(values))?;
        Ok(())
    }
}

struct Reader<R>(R);

impl<R: Read> Codec for Reader<R> {
    fn array<T: Pod>(&mut self, values: &mut Array<T>) -> Result<()> {
        let mut length = [0u8; 8];
        self.0.read_exact(&mut length)?;
        let length = u64::from_le_bytes(length);
        let bytes = length.checked_mul(size_of::<T>() as u64).context("damaged snapshot")?;
        ensure!(bytes <= MAX_ARRAY_BYTES, "damaged snapshot");
        let mut list = vec![T::zeroed(); length as usize];
        self.0.read_exact(bytemuck::cast_slice_mut(&mut list))?;
        *values = list.into();
        Ok(())
    }
}

/// Notices any change of a file by accident. Not a proof against a forgery: the
/// folder is ours, and `check` looks at every index all the same.
#[derive(Default)]
struct Digest(u64);

impl Digest {
    /// In pieces whose length is a multiple of 8, but for the last.
    fn add(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        let mut last = [0; 8];
        last[..rest.len()].copy_from_slice(rest);
        for word in words.iter().chain((!rest.is_empty()).then_some(&last)) {
            // Each step can be undone: two different words never meet.
            let mixed = self.0.rotate_left(23) ^ u64::from_le_bytes(*word);
            self.0 = mixed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
    }
}

/// Pads the arrays, and gives a digest of what it writes.
struct Padded<W> {
    out: W,
    digest: Digest,
}

impl<W: Write> Codec for Padded<W> {
    fn array<T: Pod>(&mut self, values: &mut Array<T>) -> Result<()> {
        let bytes: &[u8] = bytemuck::cast_slice(values);
        let padding = bytes.len().next_multiple_of(ALIGNMENT) - bytes.len();
        for part in [&(values.len() as u64).to_le_bytes()[..], bytes] {
            self.digest.add(part);
            self.out.write_all(part)?;
        }
        Ok(self.out.write_all(&[0; ALIGNMENT][..padding])?)
    }
}

struct InPlace {
    map: Arc<Map>,
    at: usize,
}

impl Codec for InPlace {
    fn array<T: Pod>(&mut self, values: &mut Array<T>) -> Result<()> {
        let length = self.map.get(self.at..).and_then(|rest| rest.first_chunk());
        let length = u64::from_le_bytes(*length.context("damaged snapshot")?);
        let start = self.at + size_of::<u64>();
        let array = Array::mapped(&self.map, start, usize::try_from(length)?);
        *values = array.context("damaged snapshot")?;
        self.at = start + size_of_val(&values[..]).next_multiple_of(ALIGNMENT);
        Ok(())
    }
}

/// Writes next to the target, then renames: readers never see half a file.
pub fn save(timetable: &mut Timetable, path: &Path) -> Result<()> {
    write_atomic_with(path, |file| {
        file.write_all(MAGIC)?;
        let mut encoder = zstd::stream::write::Encoder::new(file, 9)?;
        encoder.include_checksum(true)?;
        let mut writer = Writer(encoder);
        writer.timetable(timetable)?;
        writer.0.finish()?;
        Ok(())
    })
}

/// The same, uncompressed: `load` then uses the file in place. It must never be
/// written again, only replaced.
pub fn save_in_place(timetable: &mut Timetable, path: &Path) -> Result<()> {
    write_atomic_with(path, |file| {
        file.write_all(&[0; HEAD])?;
        let mut writer = Padded { out: &mut *file, digest: Digest::default() };
        writer.timetable(timetable)?;
        let digest = writer.digest.0;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(MAPPED)?;
        file.write_all(&digest.to_le_bytes())?;
        Ok(())
    })
}

/// Tells whether a file can be used without copying it in memory.
pub fn is_in_place(path: &Path) -> bool {
    let mut magic = [0u8; 8];
    File::open(path).and_then(|mut file| file.read_exact(&mut magic)).is_ok() && &magic == MAPPED
}

/// Read once in the ordinary way before it is used in place: an unreadable sector
/// is then an error, and the file is made again. In the map it would stop the
/// process, at each start.
fn check_digest(mut file: &File) -> Result<()> {
    file.seek(SeekFrom::Start(MAPPED.len() as u64))?;
    let mut expected = [0; HEAD - MAPPED.len()];
    file.read_exact(&mut expected)?;
    let (mut digest, mut bytes) = (Digest::default(), Vec::with_capacity(PIECE));
    while file.take(PIECE as u64).read_to_end(&mut bytes)? > 0 {
        digest.add(&bytes);
        bytes.clear();
    }
    ensure!(expected == digest.0.to_le_bytes(), "damaged snapshot");
    Ok(())
}

fn load_in_place(file: &File) -> Result<Timetable> {
    check_digest(file)?;
    let map = Arc::new(Map::open(file)?);
    let mut reader = InPlace { map, at: HEAD };
    let mut timetable = Timetable::default();
    reader.timetable(&mut timetable)?;
    ensure!(reader.at == reader.map.len(), "unexpected data at the end of the snapshot");
    Ok(timetable)
}

fn load_compressed(file: File) -> Result<Timetable> {
    let mut reader = Reader(zstd::stream::read::Decoder::new(file)?);
    let mut timetable = Timetable::default();
    reader.timetable(&mut timetable)?;
    // Reaching the end of the stream makes zstd verify the checksum.
    let mut rest = [0u8; 1];
    ensure!(reader.0.read(&mut rest)? == 0, "unexpected data at the end of the snapshot");
    Ok(timetable)
}

pub fn load(path: &Path) -> Result<Timetable> {
    let mut file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic)?;
    let (timetable, is_network) = match &magic {
        MAGIC => (load_compressed(file)?, false),
        MAPPED => (load_in_place(&file)?, true),
        _ => bail!("not a timetable snapshot, or an older format: rebuild it"),
    };
    ensure!(!timetable.trips.is_empty(), "the snapshot has no trip");
    check(&timetable, is_network)?;
    Ok(timetable)
}
