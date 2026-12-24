//! Binary snapshot of the timetable: the arrays as they are in memory, inside
//! one zstd frame with a checksum. Little endian only.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use bytemuck::Pod;

use super::model::{Strings, Timetable};

const MAGIC: &[u8; 8] = b"BUSTT\0\0\x03";
/// Refuses absurd lengths from a damaged file before allocating.
const MAX_ARRAY_BYTES: u64 = 512 * 1024 * 1024;

/// One field list for both directions, so that they cannot diverge.
trait Codec {
    fn array<T: Pod>(&mut self, values: &mut Vec<T>) -> Result<()>;

    fn number<T: Pod>(&mut self, value: &mut T) -> Result<()> {
        let mut one = vec![*value];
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
        let mut version = std::mem::take(&mut t.version).into_bytes();
        self.array(&mut version)?;
        t.version = String::from_utf8(version)?;
        self.array(&mut t.parts)?;
        self.number(&mut t.base_day)?;
        self.number(&mut t.day_count)?;
        self.number(&mut t.last_day)?;
        self.strings(&mut t.strings)?;
        self.strings(&mut t.search_names)?;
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
    fn array<T: Pod>(&mut self, values: &mut Vec<T>) -> Result<()> {
        self.0.write_all(&(values.len() as u64).to_le_bytes())?;
        self.0.write_all(bytemuck::cast_slice(values))?;
        Ok(())
    }
}

struct Reader<R>(R);

impl<R: Read> Codec for Reader<R> {
    fn array<T: Pod>(&mut self, values: &mut Vec<T>) -> Result<()> {
        let mut length = [0u8; 8];
        self.0.read_exact(&mut length)?;
        let length = u64::from_le_bytes(length);
        let bytes = length.checked_mul(size_of::<T>() as u64).context("damaged snapshot")?;
        ensure!(bytes <= MAX_ARRAY_BYTES, "damaged snapshot");
        *values = vec![T::zeroed(); length as usize];
        self.0.read_exact(bytemuck::cast_slice_mut(values))?;
        Ok(())
    }
}

/// Tells whether a file was written in the current format, without reading it.
pub fn is_current(path: &Path) -> bool {
    let mut magic = [0u8; 8];
    File::open(path).and_then(|mut file| file.read_exact(&mut magic)).is_ok() && &magic == MAGIC
}

/// Writes next to the target, then renames: readers never see half a file.
pub fn save(timetable: &mut Timetable, path: &Path) -> Result<()> {
    let temporary = path.with_extension("tmp");
    {
        let mut file = BufWriter::new(File::create(&temporary)?);
        file.write_all(MAGIC)?;
        let mut encoder = zstd::stream::write::Encoder::new(file, 9)?;
        encoder.include_checksum(true)?;
        let mut writer = Writer(encoder);
        writer.timetable(timetable)?;
        let file = writer.0.finish()?.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
    }
    std::fs::rename(&temporary, path)?;
    Ok(())
}

pub fn load(path: &Path) -> Result<Timetable> {
    let mut file = BufReader::new(
        File::open(path).with_context(|| format!("cannot open {}", path.display()))?,
    );
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic)?;
    ensure!(&magic == MAGIC, "not a timetable snapshot, or an older format: rebuild it");
    let mut reader = Reader(zstd::stream::read::Decoder::new(file)?);
    let mut timetable = Timetable::default();
    reader.timetable(&mut timetable)?;
    // Reaching the end of the stream makes zstd verify the checksum.
    let mut rest = [0u8; 1];
    ensure!(reader.0.read(&mut rest)? == 0, "unexpected data at the end of the snapshot");
    ensure!(!timetable.trips.is_empty(), "the snapshot has no trip");
    Ok(timetable)
}
