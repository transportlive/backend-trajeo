//! Routes and stops.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Result, ensure};

use super::source::{Limits, Row, Source, read_table, required};
use super::{Import, Interner, places};
use crate::core::text::{normalize, shown_line};
use crate::timetable::model::{NONE, Route, Stop, Timetable};

fn hex_color(row: &Row, column: usize, default: u32) -> u32 {
    std::str::from_utf8(row.bytes(column))
        .ok()
        .filter(|t| t.len() == 6)
        .and_then(|t| u32::from_str_radix(t, 16).ok())
        .unwrap_or(default)
}

/// Index of each route by its id in the feed.
pub(super) fn read_routes(
    source: &mut dyn Source,
    import: &Import,
    interner: &mut Interner,
    t: &mut Timetable,
) -> Result<HashMap<String, u32>> {
    let mut index = HashMap::new();
    let columns = [
        "route_id",
        "?route_short_name",
        "?route_long_name",
        "?route_color",
        "?route_text_color",
        "route_type",
    ];
    let found = read_table((source, import.limits), "routes.txt", &columns, |row| {
        index.insert(row.text(0)?.to_owned(), t.routes.len() as u32);
        t.routes.push(Route {
            id: interner.add(&import.naming.id(row.text(0)?)),
            short_name: interner.add(&shown_line(row.text(1)?)),
            long_name: interner.add(&import.name(row.text(2)?)),
            color: hex_color(&row, 3, 0xFF_FF_FF),
            text_color: hex_color(&row, 4, 0),
            kind: row.number(5).unwrap_or(3),
            part: 0,
        });
        Ok(())
    })?;
    required(found, "routes.txt")?;
    ensure!(t.routes.len() < usize::from(u16::MAX), "too many routes for the live frame format");
    Ok(index)
}

/// Names of the stops in other languages, by stop id or by name.
#[derive(Default)]
struct Translations {
    by_id: HashMap<Vec<u8>, BTreeSet<String>>,
    by_name: HashMap<Vec<u8>, BTreeSet<String>>,
}

fn read_translations(source: &mut dyn Source, limits: Limits) -> Result<Translations> {
    let mut found = Translations::default();
    let columns = ["table_name", "field_name", "?record_id", "?field_value", "translation"];
    read_table((source, limits), "translations.txt", &columns, |row| {
        if row.bytes(0) != b"stops" || row.bytes(1) != b"stop_name" {
            return Ok(());
        }
        let (list, key) = match (row.bytes(2), row.bytes(3)) {
            (b"", b"") => return Ok(()),
            (b"", name) => (&mut found.by_name, name),
            (id, _) => (&mut found.by_id, id),
        };
        list.entry(key.to_vec()).or_default().insert(normalize(row.text(4)?));
        Ok(())
    })?;
    Ok(found)
}

/// Index of each stop by its id in the feed.
pub(super) fn read_stops(
    source: &mut dyn Source,
    import: &Import,
    interner: &mut Interner,
    t: &mut Timetable,
) -> Result<HashMap<Vec<u8>, u32>> {
    let translations = read_translations(source, import.limits)?;
    let mut index: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut parents: Vec<Vec<u8>> = Vec::new();
    let columns = [
        "stop_id",
        "?stop_name",
        "stop_lat",
        "stop_lon",
        "?location_type",
        "?parent_station",
        "?wheelchair_boarding",
        "?platform_code",
    ];
    let found = read_table((source, import.limits), "stops.txt", &columns, |row| {
        // Entrances and boarding areas are of no use here.
        let location: u8 = row.number(4).unwrap_or(0);
        let (Some(lat), Some(lon)) = (row.number::<f64>(2), row.number::<f64>(3)) else {
            return Ok(());
        };
        if location > 1 {
            return Ok(());
        }
        index.insert(row.bytes(0).to_vec(), t.stops.len() as u32);
        parents.push(row.bytes(5).to_vec());
        let full_name = import.name(row.text(1)?);
        let (name, code) = (import.platform)(&full_name);
        let code_of = Some(shown_line(row.text(7)?)).filter(|c| !c.is_empty());
        let code = code_of.as_deref().or(code).unwrap_or_default();
        // One line for each different name.
        let mut names = vec![normalize(name)];
        for list in [translations.by_id.get(row.bytes(0)), translations.by_name.get(row.bytes(1))] {
            for other in list.into_iter().flatten() {
                if !names.contains(other) && names.len() < 8 {
                    names.push(other.clone());
                }
            }
        }
        t.search_names.push(&names.join("\n"));
        t.stops.push(Stop {
            id: interner.add(&import.naming.id(row.text(0)?)),
            name: interner.add(name),
            platform: interner.add(code),
            parent: NONE,
            lat: (lat * 1e6).round() as i32,
            lon: (lon * 1e6).round() as i32,
            is_station: u8::from(location == 1),
            wheelchair: row.number(6).unwrap_or(0),
            ..Stop::default()
        });
        Ok(())
    })?;
    required(found, "stops.txt")?;
    let mut children = vec![Vec::new(); t.stops.len()];
    for (at, parent) in parents.iter().enumerate() {
        if let Some(&parent) = index.get(parent) {
            t.stops[at].parent = parent;
            children[parent as usize].push(at as u32);
        }
    }
    places::group(import.naming.carrier, interner, t, &mut children);
    for list in children {
        t.children.extend(list);
        t.children_ends.push(t.children.len() as u32);
    }
    read_changes(source, import.limits, &index, t)?;
    Ok(index)
}

/// Shortest times to change published for whole stations. The rows about two
/// trips are left out: most of them say that one can stay in the vehicle.
fn read_changes(
    source: &mut dyn Source,
    limits: Limits,
    index: &HashMap<Vec<u8>, u32>,
    t: &mut Timetable,
) -> Result<()> {
    let columns = [
        "from_stop_id",
        "to_stop_id",
        "transfer_type",
        "?min_transfer_time",
        "?from_trip_id",
        "?to_trip_id",
    ];
    read_table((source, limits), "transfers.txt", &columns, |row| {
        let general = row.bytes(4).is_empty() && row.bytes(5).is_empty();
        let seconds = row.number::<u16>(3).filter(|s| (1..=3_600).contains(s));
        let (Some(seconds), Some(&stop)) = (seconds, index.get(row.bytes(0))) else {
            return Ok(());
        };
        if !general || row.bytes(0) != row.bytes(1) || row.bytes(2) != b"2" {
            return Ok(());
        }
        // Holds for all the platforms of the station.
        let station = match t.stops[stop as usize].parent {
            NONE => stop,
            parent => parent,
        };
        let platforms = t.platforms(station).to_vec();
        for at in platforms.into_iter().chain([station, stop]) {
            let change = &mut t.stops[at as usize].change;
            *change = (*change).max(seconds);
        }
        Ok(())
    })?;
    Ok(())
}
