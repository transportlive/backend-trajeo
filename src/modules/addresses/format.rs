//! The index file: a header, a memory part (streets, words) and a disk part
//! (house numbers, map cells). All integers are little-endian.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::FileExt;
use std::path::Path;

pub const MAGIC: &[u8; 8] = b"ADRIDX01";
pub const SECTIONS: usize = 10;
pub const HEADER_LEN: usize = 8 + 8 + 8 * SECTIONS;
/// The last sections stay on disk.
pub const MEMORY_SECTIONS: usize = 8;
/// Refuses absurd files before allocating.
const MAX_MEMORY_PART: u64 = 64 << 20;

#[derive(Clone, Copy)]
#[repr(usize)]
pub enum Section {
    /// Length-prefixed UTF-8 strings; string references are offsets here.
    Strings = 0,
    Localities,
    Streets,
    /// Sorted words: string, letter mask, posting offsets.
    Words,
    Postings,
    Places,
    /// String references of house suffixes, most frequent first.
    Suffixes,
    /// Sorted map cells with the offset of their street list.
    Cells,
    Houses,
    CellStreets,
}

pub const LOCALITY_LEN: usize = 28;
pub const STREET_LEN: usize = 40;
pub const WORD_LEN: usize = 24;
pub const PLACE_LEN: usize = 32;
pub const CELL_LEN: usize = 8;

/// One (municipality, postal code, village) combination. Streets are sorted by
/// locality, so a locality is a range of streets.
#[derive(Clone, Copy, Debug, Default)]
pub struct Locality {
    /// French, German, Dutch, then the village. 0 = none.
    pub names: [u32; 4],
    pub postal_code: u16,
    /// Rough size, 0 to 10.
    pub weight: u16,
    pub first_street: u32,
    pub end_street: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Street {
    /// French, German, Dutch. 0 = none.
    pub names: [u32; 3],
    /// Same value for the parts of one street in several localities.
    pub group: u32,
    pub lat: i32,
    pub lon: i32,
    pub houses: u32,
    pub houses_len: u32,
    pub locality: u16,
    pub lowest: u16,
    pub highest: u16,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    pub names: [u32; 3],
    pub municipality: [u32; 2],
    pub lat: i32,
    pub lon: i32,
    pub postal_code: u16,
    pub weight: u16,
}

pub struct WordEntry<'a> {
    pub text: &'a str,
    pub letters: u64,
    /// Streets, then localities, as offsets in the postings.
    pub streets: (u32, u32),
    pub localities: (u32, u32),
}

#[derive(Clone, Copy, Debug)]
pub struct HouseEntry {
    pub number: u16,
    pub suffix: u32,
    pub lat: i32,
    pub lon: i32,
}

pub fn put_varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

pub fn zigzag(value: i32) -> u32 {
    ((value << 1) ^ (value >> 31)) as u32
}

fn unzigzag(value: u32) -> i32 {
    (value >> 1) as i32 ^ -((value & 1) as i32)
}

pub struct Varints<'a>(pub &'a [u8]);

impl Iterator for Varints<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        let mut value = 0;
        for shift in [0, 7, 14, 21, 28] {
            let (&byte, rest) = self.0.split_first()?;
            self.0 = rest;
            value |= u32::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                break;
            }
        }
        Some(value)
    }
}

/// FNV-1a. Detects a truncated or damaged copy, not a forged file.
pub fn checksum(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn i32_at(bytes: &[u8], at: usize) -> i32 {
    u32_at(bytes, at) as i32
}

fn damaged(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// Degrees x 1e5: distances are then computed without overflow.
fn on_earth(lat: i32, lon: i32) -> io::Result<()> {
    let is_there = lat.unsigned_abs() <= 9_000_000 && lon.unsigned_abs() <= 18_000_000;
    is_there.then_some(()).ok_or_else(|| damaged("address index has an impossible position"))
}

pub struct AddressIndex {
    file: File,
    memory: Vec<u8>,
    /// Start of each section, relative to the end of the header, and the total.
    starts: [u64; SECTIONS + 1],
}

impl AddressIndex {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let mut header = [0; HEADER_LEN];
        file.read_exact(&mut header)?;
        if &header[..8] != MAGIC {
            return Err(damaged("not an address index, or another version"));
        }
        let word = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| header[at + i]));
        let mut starts = [0u64; SECTIONS + 1];
        for i in 0..SECTIONS {
            starts[i + 1] = starts[i]
                .checked_add(word(16 + 8 * i))
                .ok_or_else(|| damaged("bad section length"))?;
        }
        let memory_len = starts[MEMORY_SECTIONS];
        if memory_len > MAX_MEMORY_PART
            || starts[SECTIONS].checked_add(HEADER_LEN as u64) != Some(file.metadata()?.len())
        {
            return Err(damaged("address index has the wrong size"));
        }
        let mut memory = vec![0; memory_len as usize];
        file.read_exact(&mut memory)?;
        if checksum(&memory) != word(8) {
            return Err(damaged("address index is damaged"));
        }
        Ok(Self { file, memory, starts })
    }

    /// Reads everything once, and fails when something points nowhere. The readers
    /// below then find all they look for; on another file they would give nothing.
    pub(super) fn check(&self) -> io::Result<()> {
        let within = |index: usize, count: usize| {
            if index < count { Ok(()) } else { Err(damaged("address index points nowhere")) }
        };
        let (localities, streets) = (self.locality_count(), self.street_count());
        within(0, localities.min(streets))?;
        for l in (0..localities).map(|i| self.locality(i)) {
            l.names.iter().try_for_each(|n| self.held(*n))?;
            within(l.first_street as usize, l.end_street as usize)?;
            within(l.end_street as usize, streets + 1)?;
        }
        for s in (0..streets).map(|i| self.street(i)) {
            s.names.iter().try_for_each(|n| self.held(*n))?;
            within(s.locality.into(), localities)?;
            on_earth(s.lat, s.lon)?;
            for house in self.houses(&s)? {
                on_earth(house.lat, house.lon)?;
                self.held(self.suffix_name(house.suffix)?)?;
            }
        }
        for p in (0..self.place_count()).map(|i| self.place(i)) {
            on_earth(p.lat, p.lon)?;
            p.names.iter().chain(&p.municipality).try_for_each(|n| self.held(*n))?;
        }
        for at in 0..self.word_count() {
            self.held(u32_at(self.record::<WORD_LEN>(Section::Words, at), 0))?;
            let w = self.word(at);
            for (start, end) in [w.streets, w.localities] {
                self.section(Section::Postings)
                    .get(start as usize..end as usize)
                    .ok_or_else(|| damaged("address index points nowhere"))?;
            }
            self.postings(w.streets).try_for_each(|s| within(s, streets))?;
            self.postings(w.localities).try_for_each(|l| within(l, localities))?;
        }
        let cells = self.section(Section::Cells).as_chunks::<CELL_LEN>().0;
        for cell in cells.split_last().map_or(&[][..], |(_, cells)| cells) {
            self.cell_streets(u32_at(cell, 0))?.iter().try_for_each(|s| within(*s, streets))?;
        }
        Ok(())
    }

    /// Bytes held in memory.
    pub fn memory_len(&self) -> usize {
        self.memory.len()
    }

    fn section(&self, section: Section) -> &[u8] {
        let i = section as usize;
        &self.memory[self.starts[i] as usize..self.starts[i + 1] as usize]
    }

    fn record<const N: usize>(&self, section: Section, index: usize) -> &[u8] {
        &self.section(section)[index * N..][..N]
    }

    fn string_bytes(&self, offset: u32) -> Option<&[u8]> {
        let (length, rest) =
            self.section(Section::Strings).get(offset as usize..)?.split_first()?;
        rest.get(..usize::from(*length))
    }

    fn held(&self, offset: u32) -> io::Result<()> {
        let found = self.string_bytes(offset).is_some();
        found.then_some(()).ok_or_else(|| damaged("address index names nothing"))
    }

    pub(super) fn string(&self, offset: u32) -> &str {
        let bytes = self.string_bytes(offset).unwrap_or_default();
        let text = std::str::from_utf8(bytes).unwrap_or("");
        // The register ends the name of a few towns this way ("Liège_"). An index
        // made before the builder cleaned them is still good.
        text.trim_end_matches('_')
    }

    pub(super) fn locality_count(&self) -> usize {
        self.section(Section::Localities).len() / LOCALITY_LEN
    }

    pub(super) fn locality(&self, index: usize) -> Locality {
        let r = self.record::<LOCALITY_LEN>(Section::Localities, index);
        Locality {
            names: std::array::from_fn(|i| u32_at(r, 4 * i)),
            postal_code: u16_at(r, 16),
            weight: u16_at(r, 18),
            first_street: u32_at(r, 20),
            end_street: u32_at(r, 24),
        }
    }

    pub(super) fn street_count(&self) -> usize {
        self.section(Section::Streets).len() / STREET_LEN
    }

    pub(super) fn street(&self, index: usize) -> Street {
        let r = self.record::<STREET_LEN>(Section::Streets, index);
        Street {
            names: std::array::from_fn(|i| u32_at(r, 4 * i)),
            group: u32_at(r, 12),
            lat: i32_at(r, 16),
            lon: i32_at(r, 20),
            houses: u32_at(r, 24),
            houses_len: u32_at(r, 28),
            locality: u16_at(r, 32),
            lowest: u16_at(r, 34),
            highest: u16_at(r, 36),
        }
    }

    pub(super) fn place_count(&self) -> usize {
        self.section(Section::Places).len() / PLACE_LEN
    }

    pub(super) fn place(&self, index: usize) -> Place {
        let r = self.record::<PLACE_LEN>(Section::Places, index);
        Place {
            names: std::array::from_fn(|i| u32_at(r, 4 * i)),
            municipality: std::array::from_fn(|i| u32_at(r, 12 + 4 * i)),
            lat: i32_at(r, 20),
            lon: i32_at(r, 24),
            postal_code: u16_at(r, 28),
            weight: u16_at(r, 30),
        }
    }

    /// The last record only closes the posting ranges.
    pub(super) fn word_count(&self) -> usize {
        (self.section(Section::Words).len() / WORD_LEN).saturating_sub(1)
    }

    pub(super) fn word(&self, index: usize) -> WordEntry<'_> {
        let r = &self.section(Section::Words)[index * WORD_LEN..][..2 * WORD_LEN];
        WordEntry {
            text: self.string(u32_at(r, 0)),
            letters: u64::from(u32_at(r, 4)) | u64::from(u32_at(r, 8)) << 32,
            streets: (u32_at(r, 12), u32_at(r, 16)),
            localities: (u32_at(r, 16), u32_at(r, WORD_LEN + 12)),
        }
    }

    /// Ascending numbers, stored as differences.
    pub(super) fn postings(&self, (start, end): (u32, u32)) -> impl Iterator<Item = usize> {
        let range = self.section(Section::Postings).get(start as usize..end as usize);
        Varints(range.unwrap_or_default()).scan(0, |at, step| {
            // At most 32 bits each: no sum of a file wraps.
            *at += step as usize;
            Some(*at)
        })
    }

    fn suffix_name(&self, index: u32) -> io::Result<u32> {
        let names = self.section(Section::Suffixes).as_chunks::<4>().0;
        let name = names.get(index as usize).map(|bytes| u32::from_le_bytes(*bytes));
        name.ok_or_else(|| damaged("address index names nothing"))
    }

    pub(super) fn suffix(&self, index: u32) -> &str {
        self.suffix_name(index).map_or("", |name| self.string(name))
    }

    fn read_disk(&self, section: Section, offset: u32, len: usize) -> io::Result<Vec<u8>> {
        let mut bytes = vec![0; len];
        let start = HEADER_LEN as u64 + self.starts[section as usize] + u64::from(offset);
        if start + len as u64 > HEADER_LEN as u64 + self.starts[section as usize + 1] {
            return Err(damaged("address index points outside its data"));
        }
        self.file.read_exact_at(&mut bytes, start)?;
        Ok(bytes)
    }

    /// Sorted by number.
    pub(super) fn houses(&self, street: &Street) -> io::Result<Vec<HouseEntry>> {
        let bytes = self.read_disk(Section::Houses, street.houses, street.houses_len as usize)?;
        let mut values = Varints(&bytes);
        let mut houses = Vec::with_capacity(bytes.len() / 5);
        let mut last = HouseEntry { number: 0, suffix: 0, lat: street.lat, lon: street.lon };
        while let (Some(number), Some(suffix), Some(lat), Some(lon)) =
            (values.next(), values.next(), values.next(), values.next())
        {
            last = HouseEntry {
                number: last.number.wrapping_add(number as u16),
                suffix,
                lat: last.lat.wrapping_add(unzigzag(lat)),
                lon: last.lon.wrapping_add(unzigzag(lon)),
            };
            houses.push(last);
        }
        Ok(houses)
    }

    /// Streets with at least one address in a map cell.
    pub(super) fn cell_streets(&self, key: u32) -> io::Result<Vec<usize>> {
        let cells = self.section(Section::Cells).as_chunks::<CELL_LEN>().0;
        // The last record only closes the last range.
        let known = cells.split_last().map_or(&[][..], |(_, cells)| cells);
        let Ok(at) = known.binary_search_by_key(&key, |c| u32_at(c, 0)) else {
            return Ok(Vec::new());
        };
        let (start, end) = (u32_at(&cells[at], 4), u32_at(&cells[at + 1], 4));
        let bytes =
            self.read_disk(Section::CellStreets, start, end.saturating_sub(start) as usize)?;
        let mut street = 0;
        Ok(Varints(&bytes)
            .map(|step| {
                street += step as usize;
                street
            })
            .collect())
    }
}

/// Map cells of about 280 by 285 m. Coordinates are degrees x 1e5.
pub const CELL_LAT: i32 = 250;
pub const CELL_LON: i32 = 400;

pub fn cell_key(row: i32, column: i32) -> u32 {
    (row as u32) << 16 | (column as u32 & 0xffff)
}
