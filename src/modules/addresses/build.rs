//! Builds the index from the weekly BeSt Address CSV of the Walloon region
//! (SPF BOSA, CC BY 4.0). Runs offline, never inside the server.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::rc::Rc;

use anyhow::{Context, bail, ensure};

use super::format::*;
use super::text::{fold, letters, name_words, parse_house};

/// Points outside Wallonia are data errors.
const LAT: std::ops::Range<f64> = 49.4..50.9;
const LON: std::ops::Range<f64> = 2.8..6.5;
/// The real file has about 313 MB. Protects against a compression bomb.
const MAX_CSV_BYTES: u64 = 2 << 30;
/// The register has 1.8 million addresses, and rows of some 300 bytes.
const MAX_ROWS: usize = 6_000_000;
/// A quote that is never closed would load the rest of the file as one row.
const MAX_ROW_BYTES: u64 = 1 << 20;
const MAX_FIELD_BYTES: usize = 1_000;
/// All the distinct names together: about 2 MB in the real file.
const MAX_NAME_BYTES: usize = 32 << 20;

/// Fails when a single row gets too long. The reader starts a row by setting
/// the count to zero.
struct CappedRows<R> {
    input: R,
    row: Rc<Cell<u64>>,
}

impl<R: Read> Read for CappedRows<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.row.get() > MAX_ROW_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "a row is too long"));
        }
        let read = self.input.read(buffer)?;
        self.row.set(self.row.get() + read as u64);
        Ok(read)
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub rows: usize,
    pub skipped: usize,
    pub addresses: usize,
    pub streets: usize,
    pub localities: usize,
    pub places: usize,
    pub words: usize,
    pub sections: Vec<u64>,
}

#[derive(Default)]
struct Strings {
    bytes: Vec<u8>,
    known: HashMap<String, u32>,
}

impl Strings {
    /// Offset 0 is the empty string.
    fn add(&mut self, text: &str) -> u32 {
        if let Some(offset) = self.known.get(text) {
            return *offset;
        }
        let mut end = text.len().min(255);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let offset = self.bytes.len() as u32;
        self.bytes.push(end as u8);
        self.bytes.extend_from_slice(&text.as_bytes()[..end]);
        self.known.insert(text.to_owned(), offset);
        offset
    }

    fn get(&self, offset: u32) -> &str {
        let start = offset as usize;
        std::str::from_utf8(&self.bytes[start + 1..][..usize::from(self.bytes[start])])
            .unwrap_or("")
    }
}

/// Some names of the register end with a mark of their source: "Liège_".
fn plain(name: &str) -> String {
    let name = name.replace('_', " ");
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "Schlierbach,Schönberg" names a hamlet of a village: show it as such.
fn clean(name: &str) -> String {
    let name = plain(name);
    match name.split_once(',') {
        Some((street, village)) if !village.trim().is_empty() => {
            format!("{} ({})", street.trim(), village.trim())
        }
        _ => name,
    }
}

type LocalityKey = ([u32; 4], u16);
type StreetKey = (LocalityKey, u32, [u32; 3]);
type Point = (i32, i32);

fn median_point(points: &[Point]) -> Point {
    let middle = |pick: fn(&Point) -> i32| {
        let mut values: Vec<i32> = points.iter().map(pick).collect();
        let at = values.len() / 2;
        *values.select_nth_unstable(at).1
    };
    let centre = (middle(|p| p.0), middle(|p| p.1));
    // An existing address, so that the pin is on the street even if it curves.
    points
        .iter()
        .copied()
        .min_by_key(|p| {
            let (dy, dx) = (i64::from(p.0 - centre.0), i64::from(p.1 - centre.1) * 16 / 25);
            dy * dy + dx * dx
        })
        .unwrap_or(centre)
}

fn size_weight(addresses: usize) -> u16 {
    (addresses.max(1).ilog2().saturating_sub(6)).min(10) as u16
}

pub fn from_zip(zip: &Path, out: &Path) -> anyhow::Result<Report> {
    let mut archive = zip::ZipArchive::new(File::open(zip)?)?;
    ensure!(archive.len() == 1, "expected one CSV file in the archive");
    let entry = archive.by_index(0)?;
    ensure!(entry.size() <= MAX_CSV_BYTES, "the CSV file is larger than expected");
    from_csv(io::BufReader::with_capacity(1 << 20, entry.take(MAX_CSV_BYTES)), out)
}

pub fn from_csv(input: impl Read, out: &Path) -> anyhow::Result<Report> {
    let mut report = Report::default();
    let mut strings = Strings::default();
    strings.add("");

    // Read every address once; boxes of a building share its number.
    let length = Rc::new(Cell::new(0));
    let mut reader = csv::Reader::from_reader(CappedRows { input, row: length.clone() });
    let headers = reader.headers()?.clone();
    let column = |name: &str| {
        headers.iter().position(|h| h == name).with_context(|| format!("missing column {name}"))
    };
    let [lat, lon, number, postal_code, street_id, status] =
        ["EPSG:4326_lat", "EPSG:4326_lon", "house_number", "postcode", "street_id", "status"]
            .map(column);
    let (lat, lon, number, postal_code, street_id, status) =
        (lat?, lon?, number?, postal_code?, street_id?, status?);
    let municipality = [
        column("municipality_name_fr")?,
        column("municipality_name_de")?,
        column("municipality_name_nl")?,
    ];
    let village = column("postname_fr")?;
    let street_names =
        [column("streetname_fr")?, column("streetname_de")?, column("streetname_nl")?];

    let mut street_ids: HashMap<StreetKey, u32> = HashMap::new();
    let mut suffix_uses: HashMap<String, u32> = HashMap::new();
    let mut houses: Vec<(u32, u16, u32, Point)> = Vec::new();
    let mut row = csv::StringRecord::new();
    while reader.read_record(&mut row)? {
        length.set(0);
        report.rows += 1;
        ensure!(report.rows <= MAX_ROWS, "too many rows");
        ensure!(row.iter().all(|f| f.len() <= MAX_FIELD_BYTES), "a field is too long");
        ensure!(strings.bytes.len() <= MAX_NAME_BYTES, "too many names");
        let point = match (row[lat].parse::<f64>(), row[lon].parse::<f64>()) {
            (Ok(y), Ok(x)) if LAT.contains(&y) && LON.contains(&x) => {
                ((y * 1e5).round() as i32, (x * 1e5).round() as i32)
            }
            _ => {
                report.skipped += 1;
                continue;
            }
        };
        let names = street_names.map(|c| strings.add(&clean(&row[c])));
        let (Some(house), Ok(code), Ok(id), "current", true) = (
            parse_house(row[number].trim()),
            row[postal_code].parse(),
            row[street_id].parse(),
            &row[status],
            names.iter().any(|n| *n != 0),
        ) else {
            report.skipped += 1;
            continue;
        };
        let [fr, de, nl] = municipality.map(|c| strings.add(&plain(&row[c])));
        let locality = ([fr, de, nl, strings.add(&plain(&row[village]))], code);
        let next = street_ids.len() as u32;
        let street = *street_ids.entry((locality, id, names)).or_insert(next);
        let suffix =
            row[number].trim().trim_start_matches(|c: char| c.is_ascii_digit()).trim().to_owned();
        let suffix_name = strings.add(&suffix);
        *suffix_uses.entry(suffix).or_default() += 1;
        houses.push((street, house.number, suffix_name, point));
    }
    if houses.is_empty() {
        bail!("no usable address in the input");
    }

    // Streets are ordered by locality, so that a locality is a range.
    let mut order: Vec<(StreetKey, u32)> = street_ids.into_iter().collect();
    order.sort_unstable();
    let mut rank = vec![0u32; order.len()];
    for (new, (_, old)) in order.iter().enumerate() {
        rank[*old as usize] = new as u32;
    }
    let mut suffixes: Vec<(String, u32)> = suffix_uses.into_iter().collect();
    suffixes.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let suffix_ids: HashMap<u32, u32> =
        suffixes.iter().enumerate().map(|(i, (text, _))| (strings.add(text), i as u32)).collect();
    for house in &mut houses {
        house.0 = rank[house.0 as usize];
        house.2 = suffix_ids[&house.2];
    }
    houses.sort_unstable();
    houses.dedup_by_key(|h| (h.0, h.1, h.2));
    report.addresses = houses.len();

    let mut out_houses = Vec::new();
    let mut out_streets = Vec::new();
    let mut localities: Vec<(LocalityKey, Locality, Vec<Point>)> = Vec::new();
    let mut cells: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    let mut street_words: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut at = 0;
    for (index, ((locality_key, id, names), _)) in order.iter().enumerate() {
        let index = index as u32;
        let end = at + houses[at..].iter().take_while(|h| h.0 == index).count();
        let own = &houses[at..end];
        at = end;
        let points: Vec<Point> = own.iter().map(|h| h.3).collect();
        let centre = median_point(&points);

        if localities.last().is_none_or(|l| l.0 != *locality_key) {
            let locality = Locality {
                names: locality_key.0,
                postal_code: locality_key.1,
                first_street: index,
                ..Locality::default()
            };
            localities.push((*locality_key, locality, Vec::new()));
        }
        let locality_index = u16::try_from(localities.len() - 1).context("too many localities")?;
        if let Some(last) = localities.last_mut() {
            last.1.end_street = index + 1;
            last.2.extend(&points);
        }

        let start = out_houses.len();
        let mut last = (0u16, centre);
        for (_, number, suffix, point) in own {
            put_varint(&mut out_houses, u32::from(number - last.0));
            put_varint(&mut out_houses, *suffix);
            put_varint(&mut out_houses, zigzag(point.0 - last.1.0));
            put_varint(&mut out_houses, zigzag(point.1 - last.1.1));
            last = (*number, *point);
            cells
                .entry(cell_key(point.0 / CELL_LAT, point.1 / CELL_LON))
                .or_default()
                .insert(index);
        }
        for value in names.iter().copied().chain([
            *id,
            centre.0 as u32,
            centre.1 as u32,
            start as u32,
            (out_houses.len() - start) as u32,
        ]) {
            out_streets.extend_from_slice(&value.to_le_bytes());
        }
        for value in [locality_index, own[0].1, own[own.len() - 1].1, 0] {
            out_streets.extend_from_slice(&value.to_le_bytes());
        }
        for name in names {
            for word in name_words(strings.get(*name)) {
                street_words.entry(word).or_default().insert(index);
            }
        }
    }

    let mut out_localities = Vec::new();
    let mut locality_words: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    // Municipalities and villages, by their names.
    let mut places: BTreeMap<[u32; 5], BTreeMap<u16, Vec<Point>>> = BTreeMap::new();
    for (index, (_, locality, points)) in localities.iter().enumerate() {
        let [fr, de, nl, village] = locality.names;
        for name in locality.names {
            out_localities.extend_from_slice(&name.to_le_bytes());
            for word in name_words(strings.get(name)) {
                locality_words.entry(word).or_default().insert(index as u32);
            }
        }
        locality_words.entry(locality.postal_code.to_string()).or_default().insert(index as u32);
        out_localities.extend_from_slice(&locality.postal_code.to_le_bytes());
        out_localities.extend_from_slice(&size_weight(points.len()).to_le_bytes());
        out_localities.extend_from_slice(&locality.first_street.to_le_bytes());
        out_localities.extend_from_slice(&locality.end_street.to_le_bytes());

        let own_name = village == 0
            || [fr, de, nl].iter().any(|n| fold(strings.get(*n)) == fold(strings.get(village)));
        let place = if own_name { [fr, de, nl, fr, de] } else { [village, 0, 0, fr, de] };
        places.entry(place).or_default().entry(locality.postal_code).or_default().extend(points);
    }
    // Every municipality is a place, even without a village of the same name.
    let named: BTreeSet<[u32; 5]> = places.keys().copied().collect();
    for (_, locality, points) in &localities {
        let [fr, de, nl, _] = locality.names;
        let whole = [fr, de, nl, fr, de];
        if !named.contains(&whole) {
            places
                .entry(whole)
                .or_default()
                .entry(locality.postal_code)
                .or_default()
                .extend(points);
        }
    }
    let mut out_places = Vec::new();
    for (names, codes) in &places {
        // The postal code with most addresses is the centre.
        let Some((code, points)) = codes.iter().max_by_key(|(_, points)| points.len()) else {
            continue;
        };
        let centre = median_point(points);
        for value in names.iter().copied().chain([centre.0 as u32, centre.1 as u32]) {
            out_places.extend_from_slice(&value.to_le_bytes());
        }
        out_places.extend_from_slice(&code.to_le_bytes());
        out_places
            .extend_from_slice(&size_weight(codes.values().map(Vec::len).sum()).to_le_bytes());
    }

    let mut out_words = Vec::new();
    let mut postings = Vec::new();
    let all: BTreeSet<&String> = street_words.keys().chain(locality_words.keys()).collect();
    let mut put_list = |list: Option<&BTreeSet<u32>>| {
        let start = postings.len() as u32;
        put_steps(&mut postings, list.into_iter().flatten().copied());
        start.to_le_bytes()
    };
    for word in &all {
        out_words.extend_from_slice(&strings.add(word).to_le_bytes());
        out_words.extend_from_slice(&letters(word).to_le_bytes());
        out_words.extend_from_slice(&put_list(street_words.get(*word)));
        out_words.extend_from_slice(&put_list(locality_words.get(*word)));
        out_words.extend_from_slice(&[0; 4]);
    }
    let end = put_list(None);
    out_words.extend_from_slice(&[0; 12]);
    out_words.extend_from_slice(&end);
    out_words.extend_from_slice(&end);
    out_words.extend_from_slice(&[0; 4]);

    let mut out_suffixes = Vec::new();
    for (text, _) in &suffixes {
        out_suffixes.extend_from_slice(&strings.add(text).to_le_bytes());
    }
    let mut out_cells = Vec::new();
    let mut cell_streets = Vec::new();
    for (key, list) in &cells {
        out_cells.extend_from_slice(&key.to_le_bytes());
        out_cells.extend_from_slice(&(cell_streets.len() as u32).to_le_bytes());
        put_steps(&mut cell_streets, list.iter().copied());
    }
    out_cells.extend_from_slice(&u32::MAX.to_le_bytes());
    out_cells.extend_from_slice(&(cell_streets.len() as u32).to_le_bytes());

    report.streets = order.len();
    report.localities = localities.len();
    report.places = places.len();
    report.words = all.len();
    // Same order as `Section`.
    let sections: [&[u8]; SECTIONS] = [
        &strings.bytes,
        &out_localities,
        &out_streets,
        &out_words,
        &postings,
        &out_places,
        &out_suffixes,
        &out_cells,
        &out_houses,
        &cell_streets,
    ];
    report.sections = sections.iter().map(|s| s.len() as u64).collect();
    let memory = sections[..MEMORY_SECTIONS].concat();
    let mut header = MAGIC.to_vec();
    header.extend_from_slice(&checksum(&memory).to_le_bytes());
    for len in &report.sections {
        header.extend_from_slice(&len.to_le_bytes());
    }

    // Written aside, then renamed: a running server never sees half a file.
    let partial = out.with_extension("partial");
    let mut file = File::create(&partial)?;
    file.write_all(&header)?;
    file.write_all(&memory)?;
    for section in &sections[MEMORY_SECTIONS..] {
        file.write_all(section)?;
    }
    file.sync_all()?;
    std::fs::rename(&partial, out)?;
    Ok(report)
}

fn put_steps(out: &mut Vec<u8>, ascending: impl Iterator<Item = u32>) {
    let mut last = 0;
    for value in ascending {
        put_varint(out, value - last);
        last = value;
    }
}
