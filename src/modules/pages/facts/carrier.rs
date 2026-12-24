//! What a carrier, a town or the whole country has.

use std::collections::{BTreeMap, BTreeSet};

use super::{Source, count};
use crate::carriers::Carrier;
use crate::carriers::model::Profile;
use crate::core::time::Day;
use crate::modules::pages::model::Link;
use crate::modules::pages::towns::Town;

/// A line in a list.
pub struct Listed {
    pub link: Link,
    pub long_name: String,
    pub kind: &'static str,
    pub carrier: &'static Profile,
}

pub struct Stop {
    pub link: Link,
    pub carrier: &'static Profile,
    pub lines: u16,
    pub departures: u32,
}

pub struct CarrierFacts {
    pub profile: &'static Profile,
    /// Lines that run on one of the days of reference, and stops they serve.
    pub lines: usize,
    pub stops: usize,
    /// Departure of a vehicle from its first stop, on the working day.
    pub trips: u32,
    pub dataset: Option<Day>,
    /// The timetable is known until this day.
    pub until: Option<Day>,
}

fn part_of(source: &Source, profile: &Profile) -> Option<u32> {
    let t = source.timetable();
    (0u32..).zip(&t.parts).find(|(_, p)| t.text(p.id) == profile.id).map(|(at, _)| at)
}

pub fn carriers(source: &Source) -> Vec<CarrierFacts> {
    source.app.carriers.iter().map(|c| carrier(source, c.profile())).collect()
}

pub fn carrier(source: &Source, profile: &'static Profile) -> CarrierFacts {
    let t = source.timetable();
    let part = part_of(source, profile);
    let book = source.book;
    let own = |index: u32| Some(index) == part;
    let lines = book.lines.iter().filter(|l| own(t.routes[l.routes[0] as usize].part));
    let running: Vec<_> = lines.filter(|l| l.trips > 0).collect();
    let stops = book.places.iter().filter(|p| own(u32::from(t.stops[p.stop as usize].part)));
    CarrierFacts {
        profile,
        lines: running.len(),
        stops: stops.filter(|p| p.lines > 0).count(),
        trips: running.iter().map(|l| l.trips).sum(),
        dataset: part.map(|p| t.parts[p as usize].dataset_day),
        until: part.map(|p| t.parts[p as usize].last_day),
    }
}

/// The number first, as a person sorts: 2 before 10.
fn order(line: &Listed) -> (u32, String, String) {
    let digits: String = line.link.text.chars().take_while(char::is_ascii_digit).collect();
    let number = digits.parse().unwrap_or(u32::MAX);
    (number, line.link.text.clone(), line.long_name.clone())
}

fn listed(source: &Source, page: usize) -> Option<Listed> {
    let t = source.timetable();
    let main = source.book.lines[page].routes[0];
    let route = &t.routes[main as usize];
    Some(Listed {
        link: source.line_link(main)?,
        long_name: super::long_name(source, main),
        kind: super::vehicle_kind(route.kind),
        carrier: source.profile(route.part)?,
    })
}

/// All the lines of a carrier that have a page.
pub fn lines(source: &Source, profile: &Profile) -> Vec<Listed> {
    let pages = 0..source.book.lines.len();
    let own = |l: &Listed| l.carrier.id == profile.id;
    let mut all: Vec<Listed> = pages.filter_map(|page| listed(source, page)).filter(own).collect();
    all.sort_by_cached_key(order);
    all
}

fn stops_where(
    source: &Source,
    is_wanted: impl Fn(&'static Profile, f64, f64) -> bool,
) -> Vec<Stop> {
    let t = source.timetable();
    let view = |p: &super::super::book::Place| {
        let stop = &t.stops[p.stop as usize];
        let carrier = source.profile(u32::from(stop.part))?;
        is_wanted(carrier, stop.lat(), stop.lon()).then_some(())?;
        let link = source.place_link(p.stop)?;
        Some(Stop { link, carrier, lines: p.lines, departures: p.departures })
    };
    source.book.places.iter().filter(|p| p.is_indexed).filter_map(view).collect()
}

/// All its stops that have a page.
pub fn stops(source: &Source, profile: &Profile) -> Vec<Stop> {
    stops_where(source, |carrier, _, _| carrier.id == profile.id)
}

pub fn busiest(mut stops: Vec<Stop>, most: usize) -> Vec<Stop> {
    stops.sort_by_key(|s| std::cmp::Reverse(s.departures));
    stops.truncate(most);
    stops
}

pub struct TownFacts {
    pub stops: Vec<Stop>,
    /// Lines that call there, most departures first.
    pub lines: Vec<Listed>,
    /// For each carrier, how many lines and stops.
    pub carriers: Vec<(&'static Profile, usize, usize)>,
    /// Kinds of vehicles that call there.
    pub kinds: Vec<&'static str>,
}

pub fn town(source: &Source, town: &Town) -> TownFacts {
    let (t, book) = (source.timetable(), source.book);
    let stops = stops_where(source, |_, lat, lon| town.has(lat, lon));
    let mut lines: BTreeMap<u32, u32> = BTreeMap::new();
    let inside = book.places.iter().filter(|p| {
        let stop = &t.stops[p.stop as usize];
        p.lines > 0 && town.has(stop.lat(), stop.lon())
    });
    let mut found = BTreeSet::new();
    let mut served: BTreeMap<&str, usize> = BTreeMap::new();
    for place in inside {
        let part = u32::from(t.stops[place.stop as usize].part);
        *served.entry(t.text(t.parts[part as usize].id)).or_default() += 1;
        for ((_, _, kind), (route, week)) in &super::place::calls(t, &book.reference, place.stop) {
            found.insert(super::vehicle_kind(*kind));
            *lines.entry(book.line_of[*route as usize]).or_default() += count(week);
        }
    }
    let mut ranked: Vec<(u32, u32)> =
        lines.into_iter().map(|(page, calls)| (calls, page)).collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    let lines: Vec<Listed> =
        ranked.into_iter().filter_map(|(_, page)| listed(source, page as usize)).collect();
    let carriers = source.app.carriers.iter().map(Carrier::profile);
    let count = |p: &'static Profile| {
        let own = lines.iter().filter(|l| l.carrier.id == p.id).count();
        (p, own, served.get(p.id).copied().unwrap_or(0))
    };
    let carriers = carriers.map(count).filter(|c| c.2 > 0).collect();
    let kinds = ["train", "metro", "tram", "bus"].into_iter().filter(|k| found.contains(k));
    TownFacts { carriers, stops, kinds: kinds.collect(), lines }
}
