//! What was measured on one day, and how it is read in its two files; `rebuild`
//! writes them.
//!
//! The *detail* keeps each scheduled time at a stop with its delay, for as long
//! as the recorded positions. The *hourly* file only holds counters; after a
//! month or two, `month` adds them up. Neither holds a trip, a vehicle or a
//! rider.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use super::cell::Cell;
use super::file::{Groups, group_of};
use super::model::{Crowding, Measure, Quarter, is_on_time};
use crate::carriers::qualified;
use crate::core::files::{ReadError, ReadResult, present};
use crate::core::geo::{read_signed, read_varint, write_signed, write_varint};
use crate::core::time::{Day, local_hour, local_time_on};

pub const DETAIL: [u8; 4] = *b"BSD1";
pub const HOURLY: [u8; 4] = *b"BSH1";
/// What `month` leaves of a day, and what it makes of a month.
pub const THIN: [u8; 4] = *b"BSH2";
pub const MONTH: [u8; 4] = *b"BSM1";
/// Groups of stops and of routes, after the first group.
pub const STOP_GROUPS: usize = 256;
pub const ROUTE_GROUPS: usize = 16;
const DAMAGED: ReadError = ReadError::Damaged("unreadable statistics");
pub const BLOCK_SECONDS: i64 = crate::modules::history::model::BLOCK_SECONDS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Row {
    pub stop: u32,
    pub route: u32,
    pub minute: u16,
    /// Quarter in which it was measured, from local midnight.
    pub quarter: u8,
    pub main: bool,
    pub cancelled: bool,
    pub on_time: bool,
    pub delay: i16,
}

#[derive(Debug, Default)]
pub(super) struct Names {
    list: Vec<String>,
    index: HashMap<String, u32>,
}

impl Names {
    pub fn add(&mut self, name: &str) -> u32 {
        if let Some(index) = self.index.get(name) {
            return *index;
        }
        self.list.push(name.to_owned());
        self.index.insert(name.to_owned(), self.list.len() as u32 - 1);
        self.list.len() as u32 - 1
    }

    pub fn get(&self, index: u32) -> &str {
        &self.list[index as usize]
    }

    /// The place of each name in the alphabetic order.
    pub fn places(&self) -> Vec<u32> {
        let mut order: Vec<u32> = (0..self.list.len() as u32).collect();
        order.sort_unstable_by_key(|i| self.get(*i));
        let mut places = vec![0; order.len()];
        order.iter().zip(0u32..).for_each(|(i, at)| places[*i as usize] = at);
        places
    }
}

/// The measures of a group of stops.
#[derive(Debug, Default)]
pub(super) struct Rows {
    pub stops: Names,
    pub routes: Names,
    pub list: Vec<Row>,
}

impl Rows {
    /// By name, so that the same day always gives the same bytes.
    pub fn sort(&mut self) {
        let (stops, routes) = (self.stops.places(), self.routes.places());
        self.list.sort_unstable_by_key(|r| {
            let place = (stops[r.stop as usize], routes[r.route as usize]);
            (place, r.minute, Row { stop: 0, route: 0, ..*r })
        });
    }

    /// Those of the same stop and route together. Once sorted.
    pub fn chunks(&self) -> impl Iterator<Item = (&str, &str, &[Row])> {
        let chunks = self.list.chunk_by(|a, b| (a.stop, a.route) == (b.stop, b.route));
        chunks.map(|rows| (self.stops.get(rows[0].stop), self.routes.get(rows[0].route), rows))
    }

    /// Adds what a group of a detail file says, but for the refused quarters.
    pub fn read(&mut self, mut input: &[u8], is_kept: impl Fn(u8) -> bool) -> ReadResult<()> {
        let mut read = || {
            while !input.is_empty() {
                let (stop, route) = (read_id(&mut input)?, read_id(&mut input)?);
                let (stop, route) = (self.stops.add(&stop), self.routes.add(&route));
                let mut minute = 0u16;
                for _ in 0..read_varint(&mut input)? {
                    minute = minute.checked_add(u16::try_from(read_varint(&mut input)?).ok()?)?;
                    let packed = read_signed(&mut input)?;
                    let quarter = u8::try_from(i64::from(minute / 15) + (packed >> 3)).ok()?;
                    let cancelled = packed & 2 != 0;
                    let delay = if cancelled { 0 } else { read_signed(&mut input)? };
                    let row = Row {
                        stop,
                        route,
                        minute,
                        quarter,
                        main: packed & 1 != 0,
                        cancelled,
                        on_time: packed & 4 != 0,
                        delay: i16::try_from(delay).ok()?,
                    };
                    self.list.extend(is_kept(quarter).then_some(row));
                }
            }
            Some(())
        };
        read().ok_or(DAMAGED)
    }

    /// The opposite.
    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (stop, route, rows) in self.chunks() {
            write_text(&mut out, stop);
            write_text(&mut out, route);
            write_varint(&mut out, rows.len() as u64);
            let mut minute = 0;
            for r in rows {
                write_varint(&mut out, u64::from(r.minute - minute));
                minute = r.minute;
                let bits = u8::from(r.main) | u8::from(r.cancelled) << 1 | u8::from(r.on_time) << 2;
                let away = i64::from(r.quarter) - i64::from(r.minute / 15);
                write_signed(&mut out, away << 3 | i64::from(bits));
                if !r.cancelled {
                    write_signed(&mut out, i64::from(r.delay));
                }
            }
        }
        out
    }
}

/// First group of a detail file: what is not about a stop.
#[derive(Debug, Default)]
pub(super) struct Watched {
    /// Recorded steps of each quarter.
    pub steps: BTreeMap<u8, u32>,
    pub crowding: BTreeMap<(u8, String), Crowding>,
}

impl Watched {
    pub fn read(mut input: &[u8]) -> ReadResult<Self> {
        let mut found = Self::default();
        let mut read = || {
            for _ in 0..read_varint(&mut input)? {
                let quarter = u8::try_from(read_varint(&mut input)?).ok()?;
                found.steps.insert(quarter, read_u32(&mut input)?);
            }
            for _ in 0..read_varint(&mut input)? {
                let quarter = u8::try_from(read_varint(&mut input)?).ok()?;
                let route = read_id(&mut input)?;
                found.crowding.insert((quarter, route), read_crowding(&mut input)?);
            }
            Some(())
        };
        read().ok_or(DAMAGED)?;
        Ok(found)
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_varint(&mut out, self.steps.len() as u64);
        for (quarter, steps) in &self.steps {
            write_varint(&mut out, u64::from(*quarter));
            write_varint(&mut out, u64::from(*steps));
        }
        write_varint(&mut out, self.crowding.len() as u64);
        for ((quarter, route), reports) in &self.crowding {
            write_varint(&mut out, u64::from(*quarter));
            write_text(&mut out, route);
            write_crowding(&mut out, reports);
        }
        out
    }
}

/// A detail file, open.
pub(super) fn open_detail(path: &Path) -> ReadResult<(Groups, Watched)> {
    let file = Groups::open(path, &[DETAIL])?;
    let watched = Watched::read(&file.first)?;
    Ok((file, watched))
}

/// What is known about a quarter. Delays come back rounded, but on the same side
/// of the limits of "on time". An absent file knows nothing.
pub fn read_quarter(path: &Path, quarter: u8) -> ReadResult<Quarter> {
    let Some((file, watched)) = present(open_detail(path))? else { return Ok(<_>::default()) };
    let Some(steps) = watched.steps.get(&quarter).copied() else { return Ok(<_>::default()) };
    let crowding = watched.crowding.into_iter().filter(|((q, _), _)| *q == quarter);
    let crowding = crowding.map(|((_, route), reports)| (route, reports)).collect();
    let mut measures = Vec::new();
    for group in 1..=STOP_GROUPS {
        let mut rows = Rows::default();
        rows.read(&file.read(group)?, |q| q == quarter)?;
        measures.extend(rows.list.iter().map(|r| {
            let rounded = i32::from(r.delay) * super::cell::DELAY_STEP;
            let nudge = [0, 1, -1].into_iter().find(|n| is_on_time(rounded + n) == r.on_time);
            Measure {
                stop: rows.stops.get(r.stop).to_owned(),
                route: rows.routes.get(r.route).to_owned(),
                minute: r.minute,
                delay: (!r.cancelled).then_some(rounded + nudge.unwrap_or(0)),
                main: r.main,
            }
        }));
    }
    Ok(Quarter { steps, measures, crowding })
}

/// Number of a quarter in its local day. A day has 92 to 100 of them.
pub fn quarter_of(day: Day, start: i64) -> Option<u8> {
    let index = (start - local_time_on(day, 0)).div_euclid(BLOCK_SECONDS);
    u8::try_from(index).ok().filter(|i| *i < 100)
}

pub fn hour_of(day: Day, quarter: u8) -> u8 {
    local_hour(local_time_on(day, 0) + i64::from(quarter) * BLOCK_SECONDS)
}

pub fn write_text(out: &mut Vec<u8>, text: &str) {
    write_varint(out, text.len() as u64);
    out.extend_from_slice(text.as_bytes());
}

fn read_text(input: &mut &[u8]) -> Option<String> {
    let length = usize::try_from(read_varint(input)?).ok()?;
    let (text, rest) = input.split_at_checked(length)?;
    *input = rest;
    String::from_utf8(text.to_vec()).ok()
}

/// Files written before there were several carriers have shorter ids.
fn read_id(input: &mut &[u8]) -> Option<String> {
    read_text(input).map(qualified)
}

fn read_u32(input: &mut &[u8]) -> Option<u32> {
    u32::try_from(read_varint(input)?).ok()
}

pub fn write_crowding(out: &mut Vec<u8>, reports: &Crowding) {
    reports.iter().for_each(|n| write_varint(out, u64::from(*n)));
}

fn read_crowding(input: &mut &[u8]) -> Option<Crowding> {
    Some([read_u32(input)?, read_u32(input)?, read_u32(input)?])
}

pub fn write_route(out: &mut Vec<u8>, route: &str, cells: &RouteCells) {
    write_text(out, route);
    write_varint(out, cells.len() as u64);
    for (hour, (cell, reports)) in cells {
        out.push(*hour);
        cell.write(out);
        write_crowding(out, reports);
    }
}

pub fn write_cells(out: &mut Vec<u8>, cells: &BTreeMap<u8, Cell>) {
    write_varint(out, cells.len() as u64);
    for (hour, cell) in cells {
        out.push(*hour);
        cell.write(out);
    }
}

fn read_hour(input: &mut &[u8]) -> Option<u8> {
    let (&hour, rest) = input.split_first()?;
    *input = rest;
    (hour < 24).then_some(hour)
}

fn read_cells(input: &mut &[u8]) -> Option<BTreeMap<u8, Cell>> {
    (0..read_varint(input)?).map(|_| Some((read_hour(input)?, Cell::read(input)?))).collect()
}

/// Stop, route, and their counters by hour.
type StopCells = (String, String, BTreeMap<u8, Cell>);
/// Counters of a route by hour.
pub type RouteCells = BTreeMap<u8, (Cell, Crowding)>;

pub(super) fn add_route(sum: &mut RouteCells, cells: RouteCells) {
    for (hour, (cell, reports)) in cells {
        let into = sum.entry(hour).or_default();
        into.0.merge(&cell);
        into.1.iter_mut().zip(reports).for_each(|(a, b)| *a += b);
    }
}

fn read_route(input: &mut &[u8]) -> Option<(String, RouteCells)> {
    let name = read_id(input)?;
    let mut cells = BTreeMap::new();
    for _ in 0..read_varint(input)? {
        cells.insert(read_hour(input)?, (Cell::read(input)?, read_crowding(input)?));
    }
    Some((name, cells))
}

/// A scheduled time at a stop, read back.
#[derive(Clone, Debug, PartialEq)]
pub struct Timed {
    /// Day of the scheduled time, on the clock.
    pub day: Day,
    pub stop: String,
    pub route: String,
    pub minute: u16,
    /// Seconds, by steps of 30. `None` = cancelled.
    pub delay: Option<i32>,
}

/// Details of some stops on one day, and the number of recorded steps.
pub fn read_stops(path: &Path, day: Day, stops: &[String]) -> ReadResult<(u32, Vec<Timed>)> {
    let (file, watched) = open_detail(path)?;
    let steps = watched.steps.values().map(|mask| mask.count_ones()).sum();
    let mut found = Vec::new();
    for group in groups_of(stops, STOP_GROUPS) {
        let mut rows = Rows::default();
        rows.read(&file.read(1 + group)?, |_| true)?;
        for row in &rows.list {
            let (stop, route) = (rows.stops.get(row.stop), rows.routes.get(row.route));
            if !stops.iter().any(|s| s == stop) {
                continue;
            }
            let delay = (!row.cancelled).then_some(i32::from(row.delay) * super::cell::DELAY_STEP);
            // Measured on the other side of midnight.
            let shift = match i32::from(row.minute / 15) - i32::from(row.quarter) {
                48.. => -1,
                ..=-48 => 1,
                _ => 0,
            };
            let (stop, route) = (stop.to_owned(), route.to_owned());
            found.push(Timed { day: day + shift, stop, route, minute: row.minute, delay });
        }
    }
    Ok((steps, found))
}

fn groups_of(ids: &[String], count: usize) -> Vec<usize> {
    let mut groups: Vec<usize> = ids.iter().map(|id| group_of(id, count)).collect();
    groups.sort_unstable();
    groups.dedup();
    groups
}

/// The counters of one day, or of one month.
pub struct Hours {
    /// More than one for a day in progress: each holds other quarters.
    files: Vec<Groups>,
    /// Recorded steps in each hour of the clock.
    pub steps: [u32; 24],
    /// All routes together.
    pub network: BTreeMap<u8, Cell>,
}

impl Hours {
    pub fn open(path: &Path) -> ReadResult<Self> {
        Self::read(Groups::open(path, &[HOURLY, THIN, MONTH])?)
    }

    fn read(file: Groups) -> ReadResult<Self> {
        let input = &mut &file.first[..];
        let mut steps = [0; 24];
        for step in &mut steps {
            *step = read_u32(input).ok_or(DAMAGED)?;
        }
        let network = read_cells(input).ok_or(DAMAGED)?;
        Ok(Self { files: vec![file], steps, network })
    }

    /// Adds other quarters of the same day.
    pub fn join(mut self, other: Self) -> Self {
        self.files.extend(other.files);
        self.steps.iter_mut().zip(other.steps).for_each(|(a, b)| *a += b);
        for (hour, cell) in &other.network {
            self.network.entry(*hour).or_default().merge(cell);
        }
        self
    }

    pub fn magic(&self) -> [u8; 4] {
        self.files[0].magic
    }

    /// Reads everything, hence checks every checksum.
    pub(super) fn check(&self) -> ReadResult<()> {
        (0..STOP_GROUPS).try_for_each(|group| self.stop_group(group).map(|_| ()))?;
        (0..ROUTE_GROUPS).try_for_each(|group| self.route_group(group).map(|_| ()))
    }

    pub(super) fn route_group(&self, group: usize) -> ReadResult<Vec<(String, RouteCells)>> {
        let mut found: BTreeMap<String, RouteCells> = BTreeMap::new();
        for file in &self.files {
            let bytes = file.read(1 + STOP_GROUPS + group)?;
            let input = &mut &bytes[..];
            while !input.is_empty() {
                let (route, cells) = read_route(input).ok_or(DAMAGED)?;
                add_route(found.entry(route).or_default(), cells);
            }
        }
        Ok(found.into_iter().collect())
    }

    pub(super) fn stop_group(&self, group: usize) -> ReadResult<Vec<StopCells>> {
        let mut found: BTreeMap<(String, String), BTreeMap<u8, Cell>> = BTreeMap::new();
        for file in &self.files {
            let bytes = file.read(1 + group)?;
            let input = &mut &bytes[..];
            while !input.is_empty() {
                let row = (|| Some(((read_id(input)?, read_id(input)?), read_cells(input)?)))();
                let (key, cells) = row.ok_or(DAMAGED)?;
                let sum = found.entry(key).or_default();
                cells.iter().for_each(|(hour, cell)| sum.entry(*hour).or_default().merge(cell));
            }
        }
        Ok(found.into_iter().map(|((stop, route), cells)| (stop, route, cells)).collect())
    }

    /// Counters of one route by hour.
    pub fn route(&self, id: &str) -> ReadResult<RouteCells> {
        let rows = self.route_group(group_of(id, ROUTE_GROUPS))?;
        Ok(rows.into_iter().find(|(name, _)| name == id).map(|(_, c)| c).unwrap_or_default())
    }

    /// Counters of some stops: stop, route, then hours.
    pub fn stops(&self, ids: &[String]) -> ReadResult<Vec<StopCells>> {
        let mut found = Vec::new();
        for group in groups_of(ids, STOP_GROUPS) {
            found.extend(
                self.stop_group(group)?.into_iter().filter(|(stop, ..)| ids.contains(stop)),
            );
        }
        Ok(found)
    }
}
