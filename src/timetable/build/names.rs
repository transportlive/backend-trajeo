//! Names of the stops, lines and destinations in other languages.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;

use super::source::{Source, read_table};
use super::{Import, Interner};
use crate::timetable::model::{LANGUAGES, NameIn, Timetable};

/// The network has 1,700 of them. More would only be noise.
const MOST: usize = 50_000;

/// Keeps the names that differ, each once for its language, whatever the number of
/// stops that have it. Two translations of one name leave it as it is.
pub(super) fn read_names(
    source: &mut dyn Source,
    import: &Import,
    interner: &mut Interner,
    t: &mut Timetable,
    stops: &HashMap<Vec<u8>, u32>,
) -> Result<()> {
    let mut found: BTreeMap<(u32, u32), Option<u32>> = BTreeMap::new();
    let columns =
        ["table_name", "field_name", "language", "translation", "?record_id", "?field_value"];
    read_table((source, import.limits), "translations.txt", &columns, |row| {
        let is_stop = match (row.bytes(0), row.bytes(1)) {
            (b"stops", b"stop_name") => true,
            (b"routes", b"route_long_name") | (b"trips", b"trip_headsign") => false,
            _ => return Ok(()),
        };
        // "nl-BE" is "nl" here.
        let code = row.bytes(2).get(..2).unwrap_or_default().to_ascii_lowercase();
        let Some(language) = LANGUAGES.iter().position(|l| l.as_bytes() == code) else {
            return Ok(());
        };
        let clean = |text: &str| {
            let name = import.name(text);
            if is_stop { (import.platform)(&name).0.to_owned() } else { name }
        };
        let from = match row.bytes(5) {
            b"" if is_stop => match stops.get(row.bytes(4)) {
                Some(&stop) => t.stops[stop as usize].name,
                None => return Ok(()),
            },
            b"" => return Ok(()),
            _ => interner.add(&clean(row.text(5)?)),
        };
        let to = clean(row.text(3)?);
        if to.is_empty() || interner.text(from).is_empty() || found.len() >= MOST {
            return Ok(());
        }
        let to = interner.add(&to);
        let kept = found.entry((language as u32, from)).or_insert(Some(to));
        if *kept != Some(to) {
            *kept = None;
        }
        Ok(())
    })?;
    let names = found.into_iter().filter_map(|((language, from), to)| {
        to.filter(|&to| to != from).map(|to| NameIn { language, from, to })
    });
    t.names.extend(names);
    Ok(())
}
