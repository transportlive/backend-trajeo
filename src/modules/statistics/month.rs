//! Older statistics: by month instead of by day.
//!
//! A counter of one day, stop, line and hour often holds a single passage, which
//! the timetable turns into one trip and its driver. Once the positions of a
//! month are deleted, the counters of its days are added up and those that stay
//! below five passages are erased. Of each day remain the totals of the lines
//! and of the network, under the same rule.

use std::collections::BTreeMap;
use std::path::Path;

use super::cell::Cell;
use super::day::{
    HOURLY, Hours, MONTH, ROUTE_GROUPS, RouteCells, STOP_GROUPS, THIN, write_cells, write_route,
    write_text,
};
use super::file::write;
use super::model::Crowding;
use super::report::is_enough;
use crate::core::files::ReadResult;
use crate::core::geo::write_varint;

fn is_kept(cell: &Cell) -> bool {
    is_enough(cell.count())
}

fn write_first(steps: &[u32; 24], network: &BTreeMap<u8, Cell>) -> Vec<u8> {
    let mut out = Vec::new();
    steps.iter().for_each(|n| write_varint(&mut out, u64::from(*n)));
    write_cells(&mut out, network);
    out
}

fn add_routes(sums: &mut BTreeMap<String, RouteCells>, rows: Vec<(String, RouteCells)>) {
    for (route, cells) in rows {
        let sum = sums.entry(route).or_default();
        for (hour, (cell, reports)) in cells {
            let into = sum.entry(hour).or_default();
            into.0.merge(&cell);
            into.1.iter_mut().zip(reports).for_each(|(a, b)| *a += b);
        }
    }
}

/// Too few passages or reports are erased, each on its own.
fn erase_small(cells: &mut RouteCells) {
    for (cell, reports) in cells.values_mut() {
        if !is_kept(cell) {
            *cell = Cell::default();
        }
        if !is_enough(reports.iter().map(|n| u64::from(*n)).sum()) {
            *reports = Crowding::default();
        }
    }
    cells.retain(|_, (cell, reports)| is_kept(cell) || *reports != Crowding::default());
}

/// Adds up some days. One group after the other: a whole month of counters
/// would not fit in the memory of the server.
pub fn merge(days: &[Hours], output: &Path) -> ReadResult<()> {
    let mut steps = [0u32; 24];
    let mut network: BTreeMap<u8, Cell> = BTreeMap::new();
    for day in days {
        steps.iter_mut().zip(day.steps).for_each(|(a, b)| *a += b);
        for (hour, cell) in &day.network {
            network.entry(*hour).or_default().merge(cell);
        }
    }
    network.retain(|_, cell| is_kept(cell));
    let mut groups = vec![write_first(&steps, &network)];
    for group in 0..STOP_GROUPS {
        let mut sums: BTreeMap<(String, String), BTreeMap<u8, Cell>> = BTreeMap::new();
        for day in days {
            for (stop, route, cells) in day.stop_group(group)? {
                let sum = sums.entry((stop, route)).or_default();
                for (hour, cell) in cells {
                    sum.entry(hour).or_default().merge(&cell);
                }
            }
        }
        let mut out = Vec::new();
        for ((stop, route), mut cells) in sums {
            cells.retain(|_, cell| is_kept(cell));
            if !cells.is_empty() {
                write_text(&mut out, &stop);
                write_text(&mut out, &route);
                write_cells(&mut out, &cells);
            }
        }
        groups.push(out);
    }
    for group in 0..ROUTE_GROUPS {
        let mut sums = BTreeMap::new();
        for day in days {
            add_routes(&mut sums, day.route_group(group)?);
        }
        let mut out = Vec::new();
        for (route, mut cells) in sums {
            erase_small(&mut cells);
            if !cells.is_empty() {
                write_route(&mut out, &route, &cells);
            }
        }
        groups.push(out);
    }
    Ok(write(output, MONTH, &groups)?)
}

/// Leaves of a day the total of each line and of the network, under the hour 0.
pub fn thin(day: &Hours, output: &Path) -> ReadResult<()> {
    debug_assert_eq!(day.magic(), HOURLY);
    let mut network = Cell::default();
    day.network.values().for_each(|cell| network.merge(cell));
    let network = if is_kept(&network) { [(0, network)].into() } else { BTreeMap::new() };
    let mut groups = vec![write_first(&day.steps, &network)];
    groups.resize(1 + STOP_GROUPS, Vec::new());
    for group in 0..ROUTE_GROUPS {
        let mut out = Vec::new();
        for (route, cells) in day.route_group(group)? {
            let mut total = Cell::default();
            cells.values().for_each(|(cell, _)| total.merge(cell));
            total.cancelled = 0;
            if is_kept(&total) {
                write_route(&mut out, &route, &[(0, (total, Crowding::default()))].into());
            }
        }
        groups.push(out);
    }
    Ok(write(output, THIN, &groups)?)
}
