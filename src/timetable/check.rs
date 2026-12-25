//! Every index of a timetable read from the disk, before anything uses it. The
//! code that reads it later does not ask again: a wrong one would be a panic in
//! the middle of a request, day after day.

use anyhow::{Result, ensure};

use super::model::{NONE, Strings, Timetable};

/// More than a year and a half.
const MAX_DAYS: u32 = 600;
/// A trip begins within ten days of its service day.
const MAX_START: u32 = 10 * 86_400;

/// Each end follows the one before, and the last one closes the list.
fn check_ends(ends: &[u32], total: usize) -> Result<()> {
    let is_sorted = ends.is_sorted();
    let last = ends.last().map_or(0, |end| *end as usize);
    ensure!(is_sorted && last == total, "damaged snapshot: rows");
    Ok(())
}

fn check_strings(strings: &Strings) -> Result<()> {
    check_ends(&strings.ends, strings.bytes.len())
}

/// `first` and `count` stay inside a list.
fn fits(first: u32, count: u32, length: usize) -> bool {
    u64::from(first) + u64::from(count) <= length as u64
}

fn all_below(list: &[u32], length: usize) -> bool {
    list.iter().all(|index| (*index as usize) < length)
}

/// `is_network`: the timetables of the carriers have no use of the stops nor walks
/// yet.
pub(super) fn check(t: &Timetable, is_network: bool) -> Result<()> {
    check_strings(&t.strings)?;
    check_strings(&t.search_names)?;
    let (parts, routes, stops) = (t.parts.len(), t.routes.len(), t.stops.len());
    let (patterns, trips) = (t.patterns.len(), t.trips.len());
    ensure!(t.search_names.ends.len() == stops, "damaged snapshot: names");
    let texts = t.strings.ends.len();
    let is_known = |text: u32| (text as usize) < texts;
    ensure!(t.names.iter().all(|n| is_known(n.from) && is_known(n.to)), "damaged snapshot: names");
    ensure!((1..=MAX_DAYS).contains(&t.day_count), "damaged snapshot: days");
    ensure!((0..100_000).contains(&t.base_day), "damaged snapshot: first day");
    ensure!((0..100_000).contains(&t.last_day), "damaged snapshot: last day");
    let are_parts_whole = t.parts.iter().all(|p| {
        fits(p.first_route, p.route_count, routes)
            && fits(p.first_trip, p.trip_count, trips)
            && fits(p.first_suffix, p.suffix_count, t.suffixes.len())
    });
    ensure!(are_parts_whole, "damaged snapshot: parts");
    ensure!(t.routes.iter().all(|r| (r.part as usize) < parts), "damaged snapshot: lines");
    let are_stops_whole = t.stops.iter().all(|s| {
        usize::from(s.part) < parts.max(1) && (s.parent == NONE || (s.parent as usize) < stops)
    });
    ensure!(are_stops_whole, "damaged snapshot: stops");
    check_ends(&t.children_ends, t.children.len())?;
    ensure!(t.children_ends.len() == stops, "damaged snapshot: stations");
    ensure!(all_below(&t.children, stops), "damaged snapshot: platforms");

    let positions = t.pattern_stops.len();
    let lengths = [t.pattern_sequences.len(), t.pattern_rules.len(), t.pattern_along.len()];
    ensure!(lengths == [positions; 3], "damaged snapshot: positions");
    ensure!(all_below(&t.pattern_stops, stops), "damaged snapshot: stops of the variants");
    check_ends(&t.shape_ends, t.shape_bytes.len())?;
    let are_patterns_whole = t.patterns.iter().all(|p| {
        (p.route as usize) < routes
            && p.stop_count > 0
            && fits(p.first_stop, p.stop_count, positions)
            && fits(p.first_trip, p.trip_count, trips)
    });
    ensure!(are_patterns_whole, "damaged snapshot: variants");
    let times = t.arrivals.len();
    ensure!(times == t.departures.len(), "damaged snapshot: times");
    let are_trips_whole = t.trips.iter().all(|trip| {
        t.patterns.get(trip.pattern as usize).is_some_and(|pattern| {
            let part = &t.parts[t.routes[pattern.route as usize].part as usize];
            fits(trip.profile, pattern.stop_count, times)
                && trip.start <= MAX_START
                && (part.suffix_count == 0 || (trip.low as usize) < t.suffixes.len())
        })
    });
    ensure!(are_trips_whole, "damaged snapshot: trips");
    ensure!(
        t.trips_by_id.len() == trips && all_below(&t.trips_by_id, trips),
        "damaged snapshot: ids of the trips"
    );
    if !is_network {
        return Ok(());
    }
    let is_listed = t.routes_by_id.len() == routes && all_below(&t.routes_by_id, routes);
    ensure!(is_listed, "damaged snapshot: ids of the lines");
    let is_listed = t.stops_by_id.len() == stops && all_below(&t.stops_by_id, stops);
    ensure!(is_listed, "damaged snapshot: ids of the stops");
    check_ends(&t.uses_ends, t.uses.len())?;
    check_ends(&t.transfer_ends, t.transfers.len())?;
    ensure!([t.uses_ends.len(), t.transfer_ends.len()] == [stops; 2], "damaged snapshot: uses");
    let are_uses_whole = t.uses.iter().all(|usage| {
        (usage.pattern as usize) < patterns
            && usage.position < t.patterns[usage.pattern as usize].stop_count
    });
    ensure!(are_uses_whole, "damaged snapshot: uses");
    ensure!(t.transfers.iter().all(|link| (link.to as usize) < stops), "damaged snapshot: walks");
    Ok(())
}
