//! Writes the two files of a day from what is known of its quarters.
//!
//! One group of stops after the other: a whole day has more than a million
//! measures, tens of megabytes if they were in memory together.

use std::collections::BTreeMap;
use std::path::Path;

use super::cell::{Cell, delay_step};
use super::day::*;
use super::file::{Groups, Packed, group_of};
use super::model::{Quarter, is_on_time};
use crate::core::files::ReadResult;
use crate::core::geo::write_varint;
use crate::core::time::Day;

enum Content {
    File(Groups),
    /// Groups of stops, not encoded yet.
    Memory(Vec<Rows>),
}

/// Some quarters of a day.
pub struct Source {
    watched: Watched,
    content: Content,
}

impl Source {
    pub fn open(path: &Path) -> ReadResult<Self> {
        let (file, watched) = open_detail(path)?;
        Ok(Self { watched, content: Content::File(file) })
    }

    pub fn has(&self, quarter: u8) -> bool {
        self.watched.steps.contains_key(&quarter)
    }

    /// Reads everything, hence checks every checksum.
    pub fn checked(self) -> ReadResult<Self> {
        (0..STOP_GROUPS)
            .try_for_each(|group| self.add_to(&mut Rows::default(), group, |_| true))?;
        Ok(self)
    }

    pub fn new(number: u8, quarter: &Quarter) -> Self {
        let mut watched = Watched { steps: [(number, quarter.steps)].into(), ..<_>::default() };
        let crowding = quarter.crowding.iter();
        watched.crowding.extend(crowding.map(|(id, reports)| ((number, id.clone()), *reports)));
        let mut groups: Vec<Rows> = (0..STOP_GROUPS).map(|_| Rows::default()).collect();
        for measure in &quarter.measures {
            let rows = &mut groups[group_of(&measure.stop, STOP_GROUPS)];
            rows.list.push(Row {
                stop: rows.stops.add(&measure.stop),
                route: rows.routes.add(&measure.route),
                minute: measure.minute,
                quarter: number,
                main: measure.main,
                cancelled: measure.delay.is_none(),
                on_time: measure.delay.is_some_and(is_on_time),
                delay: measure.delay.map_or(0, delay_step),
            });
        }
        Self { watched, content: Content::Memory(groups) }
    }

    fn add_to(&self, to: &mut Rows, group: usize, is_kept: impl Fn(u8) -> bool) -> ReadResult<()> {
        let from = match &self.content {
            Content::File(file) => return to.read(&file.read(1 + group)?, is_kept),
            Content::Memory(groups) => &groups[group],
        };
        for row in from.list.iter().filter(|row| is_kept(row.quarter)) {
            let stop = to.stops.add(from.stops.get(row.stop));
            let route = to.routes.add(from.routes.get(row.route));
            to.list.push(Row { stop, route, ..*row });
        }
        Ok(())
    }
}

fn count(cell: &mut Cell, row: &Row) {
    if row.cancelled {
        cell.cancelled += 1;
    } else {
        cell.add(row.delay, row.on_time);
    }
}

/// Joins the sources in the files of a day. What the last one says about a quarter
/// replaces what the others do: joining the same again changes nothing.
pub fn rebuild(day: Day, sources: &[Source], detail: &Path, hourly: &Path) -> ReadResult<()> {
    let mut watched = Watched::default();
    let mut owners: BTreeMap<u8, usize> = BTreeMap::new();
    for (at, source) in sources.iter().enumerate() {
        watched.steps.extend(&source.watched.steps);
        owners.extend(source.watched.steps.keys().map(|quarter| (*quarter, at)));
    }
    let is_owner = |quarter: u8, at: usize| owners.get(&quarter).is_none_or(|owner| *owner == at);
    for (at, source) in sources.iter().enumerate() {
        let kept =
            source.watched.crowding.iter().filter(|((quarter, _), _)| is_owner(*quarter, at));
        watched.crowding.extend(kept.map(|(key, reports)| (key.clone(), *reports)));
    }

    let hours: Vec<u8> = (0..100).map(|quarter| hour_of(day, quarter)).collect();
    let hour = |quarter: u8| hours[usize::from(quarter).min(99)];
    let mut routes: BTreeMap<String, RouteCells> = BTreeMap::new();
    let mut network: BTreeMap<u8, Cell> = BTreeMap::new();
    let mut details = Packed::default();
    let mut counters = Packed::default();
    for group in 0..STOP_GROUPS {
        let mut rows = Rows::default();
        for (at, source) in sources.iter().enumerate() {
            source.add_to(&mut rows, group, |quarter| is_owner(quarter, at))?;
        }
        rows.sort();
        details.push(&rows.write())?;
        let mut out = Vec::new();
        for (stop, route, rows) in rows.chunks() {
            let mut cells: BTreeMap<u8, Cell> = BTreeMap::new();
            for row in rows {
                let hour = hour(row.quarter);
                count(cells.entry(hour).or_default(), row);
                if row.main {
                    let own = routes.entry(route.to_owned()).or_default();
                    count(&mut own.entry(hour).or_default().0, row);
                    count(network.entry(hour).or_default(), row);
                }
            }
            write_text(&mut out, stop);
            write_text(&mut out, route);
            write_cells(&mut out, &cells);
        }
        counters.push(&out)?;
    }
    for ((quarter, route), reports) in &watched.crowding {
        let cell = routes.entry(route.clone()).or_default().entry(hour(*quarter)).or_default();
        cell.1.iter_mut().zip(reports).for_each(|(sum, n)| *sum += n);
    }

    let mut steps = [0u32; 24];
    for (quarter, mask) in &watched.steps {
        steps[usize::from(hour(*quarter))] += mask.count_ones();
    }
    let mut first = Vec::new();
    steps.iter().for_each(|n| write_varint(&mut first, u64::from(*n)));
    write_cells(&mut first, &network);
    let mut by_group = vec![Vec::new(); ROUTE_GROUPS];
    for (route, cells) in &routes {
        write_route(&mut by_group[group_of(route, ROUTE_GROUPS)], route, cells);
    }
    by_group.iter().try_for_each(|group| counters.push(group))?;
    details.write(detail, DETAIL, &watched.write())?;
    Ok(counters.write(hourly, HOURLY, &first)?)
}
