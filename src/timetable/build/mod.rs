//! Turns the GTFS archive of one carrier into a `Timetable` with a single part.
//! Runs as a separate short process, so its memory peak never reaches the server.
//! `carriers::merge` then joins the parts and finds the walks between stops.

mod names;
mod network;
mod places;
mod services;
mod shapes;
mod source;
mod spill;
mod trips;

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use sha2::{Digest, Sha256};

use super::model::*;
use super::naming::Naming;
use crate::core::text::shown_line;
use crate::core::time::{Day, parse_gtfs_date, parse_iso_date};
use services::read_services;
use source::read_table;
pub use source::{Limits, Source, ZipSource};

/// How to read the archive of one carrier.
#[derive(Clone, Copy, Debug)]
pub struct Import {
    pub naming: Naming,
    pub limits: Limits,
    /// Makes the names of stops, lines and destinations readable.
    pub clean_name: fn(&str) -> String,
    /// Splits the name of a platform into its place and its code, for the carriers
    /// that describe the platforms of a place as so many stations.
    pub platform: fn(&str) -> (&str, Option<&str>),
    /// Tracks that the trains follow when the archive has no shapes, see `rails`.
    pub tracks: Option<&'static [u8]>,
}

/// For the names that hold no platform.
pub fn whole(name: &str) -> (&str, Option<&str>) {
    (name, None)
}

#[derive(Default)]
struct Interner {
    strings: Strings,
    index: HashMap<String, u32>,
}

impl Import {
    /// A name as it may be shown: the first and only place where the names of an
    /// archive enter.
    fn name(&self, text: &str) -> String {
        (self.clean_name)(&shown_line(text))
    }
}

impl Interner {
    fn text(&self, index: u32) -> &str {
        self.strings.get(index)
    }

    fn add(&mut self, text: &str) -> u32 {
        if let Some(&index) = self.index.get(text) {
            return index;
        }
        let index = self.strings.push(text);
        self.index.insert(text.to_owned(), index);
        index
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub trips: usize,
    pub stop_times: usize,
    pub skipped_trips: usize,
    pub patterns: usize,
    pub profiles: usize,
    pub shape_points: usize,
    pub kept_points: usize,
}

pub fn sorted_by_text(count: usize, text: impl Fn(u32) -> String) -> Vec<u32> {
    let mut order: Vec<u32> = (0..count as u32).collect();
    order.sort_by_cached_key(|&i| text(i));
    order
}

/// Some versions begin with the date of the dataset, in one form or the other.
fn date_in(version: &str) -> Option<Day> {
    let begin = |length| version.get(..length);
    begin(8).and_then(parse_gtfs_date).or_else(|| begin(10).and_then(parse_iso_date))
}

/// `spill` is a folder for the rows that would take too much memory; without it
/// everything stays in memory.
pub fn build(
    source: &mut dyn Source,
    import: &Import,
    spill: Option<&Path>,
) -> Result<(Timetable, Report)> {
    let mut report = Report::default();
    let mut interner = Interner::default();
    let mut t = Timetable::default();
    let limits = import.limits;

    // Feed description.
    let (mut feed_end, mut dataset_day) = (None, None);
    let mut feed_version = String::new();
    let columns = ["?feed_version", "?feed_end_date", "?feed_start_date"];
    read_table((&mut *source, limits), "feed_info.txt", &columns, |row| {
        feed_version = row.text(0)?.to_owned();
        feed_end = parse_gtfs_date(row.text(1)?);
        dataset_day = date_in(&feed_version).or(parse_gtfs_date(row.text(2)?));
        Ok(())
    })?;
    let services = read_services(source, limits, feed_end, dataset_day)?;
    (t.base_day, t.day_count, t.last_day) =
        (services.base_day, services.day_count, services.last_day);
    t.service_bits = services.bits.into();

    let routes = network::read_routes(source, import, &mut interner, &mut t)?;
    let stops = network::read_stops(source, import, &mut interner, &mut t)?;
    names::read_names(source, import, &mut interner, &mut t, &stops)?;
    let shapes = shapes::read_shapes(source, limits, spill, &mut t, &mut report)?;
    let known = trips::Known { routes, services: services.index, stops, shapes };
    trips::read_trips(source, import, spill, known, (&mut interner, &mut t, &mut report))?;

    let id = interner.add(import.naming.carrier);
    let label: String =
        feed_version.chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect();
    t.strings = std::mem::take(&mut interner.strings);
    t.version = format!("{label}-{}", content_hash(&t));
    let version = t.strings.push(&t.version);
    t.parts = vec![Part {
        id,
        version,
        dataset_day: dataset_day.unwrap_or(t.base_day),
        last_day: t.last_day,
        trip_ids: import.naming.trip_ids as u32,
        first_route: 0,
        route_count: t.routes.len() as u32,
        first_trip: 0,
        trip_count: t.trips.len() as u32,
        first_suffix: 0,
        suffix_count: t.suffixes.len() as u32,
    }]
    .into();
    Ok((t, report))
}

fn content_hash(t: &Timetable) -> String {
    let mut hash = Sha256::new();
    hash.update(&t.strings.bytes[..]);
    hash.update(bytemuck::cast_slice::<_, u8>(&t.routes));
    hash.update(bytemuck::cast_slice::<_, u8>(&t.trips));
    hash.update(bytemuck::cast_slice::<_, u8>(&t.service_bits));
    hash.update(&t.shape_bytes[..]);
    hash.finalize()[..4].iter().map(|b| format!("{b:02x}")).collect()
}
