//! A stop: the lines that call there, their hours, and what is close.

use std::collections::BTreeMap;

use super::{Sign, Source, Week, add, app_path, sign};
use crate::app::App;
use crate::carriers::model::Profile;
use crate::carriers::selection::kind_names;
use crate::core::time::Day;
use crate::modules::pages::book::{Place, Reference};
use crate::modules::pages::model::Link;
use crate::modules::pages::paths::Kind;
use crate::modules::pages::towns::{Town, around};
use crate::timetable::Timetable;
use crate::timetable::model::{NO_PICKUP, NONE};
use crate::timetable::naming::hash64;

/// Changes on foot that a page shows.
const MAX_NEAR: usize = 12;

/// A line in one direction.
pub struct Row {
    pub sign: Sign,
    pub headsign: String,
    pub week: Week,
}

pub struct Near {
    pub name: String,
    pub carrier: &'static Profile,
    pub meters: u32,
    pub lines: Vec<String>,
    pub page: Option<Link>,
}

pub struct PlaceFacts {
    pub key: u64,
    pub name: String,
    /// In the other languages, as people type them.
    pub other_names: Vec<String>,
    pub carrier: &'static Profile,
    pub kinds: Vec<&'static str>,
    pub lat: f64,
    pub lon: f64,
    pub app_path: String,
    /// Most departures first.
    pub rows: Vec<Row>,
    pub near: Vec<Near>,
    pub town: Option<&'static Town>,
    pub municipality: Option<String>,
    pub dataset: Day,
}

/// Number, destination and kind of a line, with a route that has them.
pub type Calls<'a> = BTreeMap<(&'a str, &'a str, u32), (u32, Week)>;

/// The departures of a stop on the days of reference.
pub fn calls<'a>(t: &'a Timetable, reference: &Reference, stop: u32) -> Calls<'a> {
    let mut found = Calls::new();
    let single = [stop];
    let platforms = match t.platforms(stop) {
        [] => &single[..],
        list => list,
    };
    for usage in platforms.iter().flat_map(|&p| t.stop_uses(p)) {
        let (pattern, position) = (&t.patterns[usage.pattern as usize], usage.position);
        let rules = t.pattern_rules[(pattern.first_stop + position) as usize];
        // Nobody can leave from here with it.
        if rules & NO_PICKUP != 0 || position + 1 == pattern.stop_count {
            continue;
        }
        let route = &t.routes[pattern.route as usize];
        for (at, day) in reference.iter().enumerate() {
            let Some((_, trips)) = day else { continue };
            for &trip in trips.of(usage.pattern) {
                let headsign = t.text(t.trips[trip as usize].headsign);
                let key = (t.text(route.short_name), headsign, route.kind);
                let call = found.entry(key).or_insert((pattern.route, Week::default()));
                add(&mut call.1[at], t.departure(trip, position));
            }
        }
    }
    found
}

/// Changes when the page has something new to say.
pub fn hash(t: &Timetable, stop: u32, calls: &Calls) -> u64 {
    let mut said = t.text(t.stops[stop as usize].name).to_owned();
    for ((number, headsign, kind), (_, week)) in calls {
        said += &format!("\n{number}\t{headsign}\t{kind}");
        // Without the number of trips, which moves a little from day to day.
        for hours in week.iter().flatten() {
            said += &format!("\t{} {}", hours.first, hours.last);
        }
    }
    hash64(said.as_bytes())
}

fn capitalized(name: &str) -> String {
    let word = |w: &str| {
        let mut letters = w.chars();
        let first = letters.next().map(|c| c.to_uppercase().collect::<String>());
        first.unwrap_or_default() + letters.as_str()
    };
    name.split(' ').map(word).collect::<Vec<_>>().join(" ")
}

/// `brux brus luxemb` next to `brussel luxemburg`: cut to fit on a sign, no
/// help to anybody.
fn is_shortened(name: &str, all: &[&str]) -> bool {
    let is_start = |word: &str, longer: &str| {
        word.chars().count() >= 3 && longer.len() > word.len() && longer.starts_with(word)
    };
    let words = all.iter().filter(|n| **n != name).flat_map(|n| n.split(' '));
    let words: Vec<&str> = words.collect();
    name.split(' ').any(|word| words.iter().any(|longer| is_start(word, longer)))
}

/// Stops of others and of the same carrier that can be reached on foot.
fn near(source: &Source, stop: u32) -> Vec<Near> {
    let t = source.timetable();
    let mut closest: BTreeMap<u32, u32> = BTreeMap::new();
    for platform in t.boarding(stop) {
        for link in t.stop_transfers(platform) {
            let parent = t.stops[link.to as usize].parent;
            let place = if parent == NONE { link.to } else { parent };
            let meters = closest.entry(place).or_insert(link.meters);
            *meters = link.meters.min(*meters);
        }
    }
    closest.remove(&stop);
    let mut all: Vec<(bool, u32, u32)> = closest
        .into_iter()
        .map(|(place, meters)| {
            let same = t.stops[place as usize].part == t.stops[stop as usize].part;
            (same, meters, place)
        })
        .collect();
    // The other carriers first: that is what each of them shows least.
    all.sort_unstable();
    let view = |(_, meters, place): (bool, u32, u32)| {
        let entry = &t.stops[place as usize];
        let calls = calls(t, &source.book.reference, place);
        let mut lines: Vec<String> =
            calls.keys().map(|(number, ..)| (*number).to_owned()).collect();
        lines.dedup();
        (!lines.is_empty()).then_some(Near {
            name: t.text(entry.name).to_owned(),
            carrier: source.profile(u32::from(entry.part))?,
            meters,
            lines,
            page: source.place_link(place),
        })
    };
    all.into_iter().filter_map(view).take(MAX_NEAR).collect()
}

pub fn municipality(app: &App, lat: f64, lon: f64) -> Option<String> {
    let hit = app.addresses.get()?.reverse(lat, lon, 250.0).ok()??;
    (!hit.municipality.is_empty()).then_some(hit.municipality)
}

pub fn read(source: &Source, place: &Place) -> Option<PlaceFacts> {
    let t = source.timetable();
    let stop = &t.stops[place.stop as usize];
    let carrier = source.profile(u32::from(stop.part))?;
    let calls = calls(t, &source.book.reference, place.stop);
    let mut rows: Vec<Row> = calls
        .into_iter()
        .map(|((_, headsign, _), (route, week))| Row {
            sign: sign(source, route),
            headsign: headsign.to_owned(),
            week,
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(super::count(&r.week)));
    let names: Vec<&str> =
        t.search_names.get(place.stop).split('\n').filter(|n| !n.is_empty()).collect();
    let other_names = names.iter().skip(1).filter(|n| !is_shortened(n, &names));
    // What calls here on these days, or else what may call here.
    let mut kinds = kind_names(stop.kinds);
    if !rows.is_empty() {
        kinds.retain(|kind| rows.iter().any(|r| r.sign.kind == *kind));
    }
    let (lat, lon) = (stop.lat(), stop.lon());
    Some(PlaceFacts {
        key: place.key,
        name: t.text(stop.name).to_owned(),
        other_names: other_names.map(|n| capitalized(n)).collect(),
        carrier,
        kinds,
        lat,
        lon,
        app_path: app_path(Kind::Place, t.text(stop.id)),
        rows,
        near: near(source, place.stop),
        town: around(lat, lon),
        municipality: municipality(source.app, lat, lon),
        dataset: t.parts[stop.part as usize].dataset_day,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cut_for_a_sign_are_not_shown() {
        let names = ["bruxelles luxembourg", "brussel luxemburg", "brux brus luxemb"];
        assert!(is_shortened(names[2], &names));
        assert!(!is_shortened(names[1], &names));
        assert!(!is_shortened("luik guillemins", &["liege guillemins", "luik guillemins"]));
    }
}
