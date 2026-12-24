//! What was measured on one day, and its two files.
//!
//! The *detail* keeps each scheduled time at a stop with its delay, for as long
//! as the recorded positions. The *hourly* file only holds counters; after a
//! month or two, `month` adds them up. Neither holds a trip, a vehicle or a
//! rider.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::{Context, Result};

use super::cell::{Cell, delay_step};
use super::file::{Groups, group_of, write};
use crate::carriers::qualified;
use crate::core::geo::{read_signed, read_varint, write_signed, write_varint};
use crate::core::time::{Day, local_hour, local_time_on};
use crate::modules::open_data::is_on_time;

const DETAIL: [u8; 4] = *b"BSD1";
pub const HOURLY: [u8; 4] = *b"BSH1";
/// What `month` leaves of a day, and what it makes of a month.
pub const THIN: [u8; 4] = *b"BSH2";
pub const MONTH: [u8; 4] = *b"BSM1";
/// Groups of stops and of routes, after the first group.
pub const STOP_GROUPS: usize = 256;
pub const ROUTE_GROUPS: usize = 16;
pub const BLOCK_SECONDS: i64 = crate::modules::history::recorder::BLOCK_SECONDS;

/// One scheduled time at one stop.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    pub stop: String,
    pub route: String,
    /// Scheduled time, minutes since midnight on the clock.
    pub minute: u16,
    /// Seconds. `None` = cancelled.
    pub delay: Option<i32>,
    /// The one that counts for the route: each trip has one, half way.
    pub main: bool,
}

/// Rider reports on a route: seats, standing, full.
pub type Crowding = [u32; 3];

/// A quarter of an hour, as it is being measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quarter {
    /// Recorded steps of 30 seconds, one bit for each.
    pub steps: u32,
    pub measures: Vec<Measure>,
    pub crowding: BTreeMap<String, Crowding>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    stop: u32,
    route: u32,
    minute: u16,
    /// Quarter in which it was measured, from local midnight.
    quarter: u8,
    main: bool,
    cancelled: bool,
    on_time: bool,
    delay: i16,
}

#[derive(Debug, Default)]
struct Names {
    list: Vec<String>,
    index: HashMap<String, u32>,
}

impl Names {
    fn add(&mut self, name: &str) -> u32 {
        if let Some(index) = self.index.get(name) {
            return *index;
        }
        self.list.push(name.to_owned());
        self.index.insert(name.to_owned(), self.list.len() as u32 - 1);
        self.list.len() as u32 - 1
    }

    fn get(&self, index: u32) -> &str {
        &self.list[index as usize]
    }
}

/// A whole day in memory: a few megabytes, only while it is written.
#[derive(Debug, Default)]
pub struct DayData {
    day: Day,
    stops: Names,
    routes: Names,
    rows: Vec<Row>,
    steps: BTreeMap<u8, u32>,
    crowding: BTreeMap<(u8, String), Crowding>,
}

/// Number of a quarter in its local day. A day has 92 to 100 of them.
pub fn quarter_of(day: Day, start: i64) -> Option<u8> {
    let index = (start - local_time_on(day, 0)).div_euclid(BLOCK_SECONDS);
    u8::try_from(index).ok().filter(|i| *i < 100)
}

fn hour_of(day: Day, quarter: u8) -> u8 {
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

fn write_crowding(out: &mut Vec<u8>, reports: &Crowding) {
    reports.iter().for_each(|n| write_varint(out, u64::from(*n)));
}

fn read_crowding(input: &mut &[u8]) -> Option<Crowding> {
    Some([read_u32(input)?, read_u32(input)?, read_u32(input)?])
}

impl DayData {
    pub fn new(day: Day) -> Self {
        Self { day, ..Default::default() }
    }

    /// Reads the detail file; an absent one is an empty day.
    pub fn load(path: &Path, day: Day) -> Result<Self> {
        let mut data = Self::new(day);
        if !path.exists() {
            return Ok(data);
        }
        let groups = Groups::open(path, &[DETAIL])?;
        data.read_first(&mut &groups.first[..]).context("damaged statistics file")?;
        for index in 1..=STOP_GROUPS {
            let bytes = groups.read(index)?;
            for (stop, route, row) in read_rows(&mut &bytes[..]).context("damaged file")? {
                let (stop, route) = (data.stops.add(&stop), data.routes.add(&route));
                data.rows.push(Row { stop, route, ..row });
            }
        }
        Ok(data)
    }

    fn read_first(&mut self, input: &mut &[u8]) -> Option<()> {
        for _ in 0..read_varint(input)? {
            let quarter = u8::try_from(read_varint(input)?).ok()?;
            self.steps.insert(quarter, read_u32(input)?);
        }
        for _ in 0..read_varint(input)? {
            let quarter = u8::try_from(read_varint(input)?).ok()?;
            let route = read_id(input)?;
            self.crowding.insert((quarter, route), read_crowding(input)?);
        }
        Some(())
    }

    /// Replaces everything that is known about a quarter: writing the same one
    /// again changes nothing.
    pub fn put(&mut self, quarter: u8, data: &Quarter) {
        self.rows.retain(|r| r.quarter != quarter);
        self.crowding.retain(|(q, _), _| *q != quarter);
        self.steps.insert(quarter, data.steps);
        for measure in &data.measures {
            let row = Row {
                stop: self.stops.add(&measure.stop),
                route: self.routes.add(&measure.route),
                minute: measure.minute,
                quarter,
                main: measure.main,
                cancelled: measure.delay.is_none(),
                on_time: measure.delay.is_some_and(is_on_time),
                delay: measure.delay.map_or(0, delay_step),
            };
            self.rows.push(row);
        }
        for (route, reports) in &data.crowding {
            self.crowding.insert((quarter, route.clone()), *reports);
        }
    }

    /// What is known about a quarter. Delays come back rounded, but on the same
    /// side of the limits of "on time".
    pub fn quarter(&self, quarter: u8) -> Quarter {
        let measure = |r: &Row| {
            let rounded = i32::from(r.delay) * super::cell::DELAY_STEP;
            let nudge = [0, 1, -1].into_iter().find(|n| is_on_time(rounded + n) == r.on_time);
            Measure {
                stop: self.stops.get(r.stop).to_owned(),
                route: self.routes.get(r.route).to_owned(),
                minute: r.minute,
                delay: (!r.cancelled).then_some(rounded + nudge.unwrap_or(0)),
                main: r.main,
            }
        };
        let crowding = self.crowding.iter().filter(|((q, _), _)| *q == quarter);
        Quarter {
            steps: self.steps.get(&quarter).copied().unwrap_or(0),
            measures: self.rows.iter().filter(|r| r.quarter == quarter).map(measure).collect(),
            crowding: crowding.map(|((_, route), reports)| (route.clone(), *reports)).collect(),
        }
    }

    pub fn save(&mut self, detail: &Path, hourly: &Path) -> Result<()> {
        // By name, so that the same day always gives the same bytes.
        let order = |names: &Names| {
            let mut order: Vec<u32> = (0..names.list.len() as u32).collect();
            order.sort_unstable_by_key(|i| names.get(*i));
            let mut place = vec![0; order.len()];
            order.iter().zip(0u32..).for_each(|(i, at)| place[*i as usize] = at);
            place
        };
        let (stops, routes) = (order(&self.stops), order(&self.routes));
        self.rows.sort_unstable_by_key(|r| {
            let place = (stops[r.stop as usize], routes[r.route as usize]);
            (place, r.minute, Row { stop: 0, route: 0, ..*r })
        });
        write(detail, DETAIL, &self.detail())?;
        write(hourly, HOURLY, &self.hourly())
    }

    fn detail(&self) -> Vec<Vec<u8>> {
        let mut groups = vec![Vec::new(); 1 + STOP_GROUPS];
        let first = &mut groups[0];
        write_varint(first, self.steps.len() as u64);
        for (quarter, steps) in &self.steps {
            write_varint(first, u64::from(*quarter));
            write_varint(first, u64::from(*steps));
        }
        write_varint(first, self.crowding.len() as u64);
        for ((quarter, route), reports) in &self.crowding {
            write_varint(first, u64::from(*quarter));
            write_text(first, route);
            write_crowding(first, reports);
        }
        for rows in self.rows.chunk_by(|a, b| (a.stop, a.route) == (b.stop, b.route)) {
            let stop = self.stops.get(rows[0].stop);
            let out = &mut groups[1 + group_of(stop, STOP_GROUPS)];
            write_text(out, stop);
            write_text(out, self.routes.get(rows[0].route));
            write_varint(out, rows.len() as u64);
            let mut minute = 0;
            for r in rows {
                write_varint(out, u64::from(r.minute - minute));
                minute = r.minute;
                let bits = u8::from(r.main) | u8::from(r.cancelled) << 1 | u8::from(r.on_time) << 2;
                let away = i64::from(r.quarter) - i64::from(r.minute / 15);
                write_signed(out, away << 3 | i64::from(bits));
                if !r.cancelled {
                    write_signed(out, i64::from(r.delay));
                }
            }
        }
        groups
    }

    fn hourly(&self) -> Vec<Vec<u8>> {
        let hours: Vec<u8> = (0..100).map(|q| hour_of(self.day, q)).collect();
        let hour = |quarter: u8| hours[usize::from(quarter).min(99)];
        let mut steps = [0u32; 24];
        for (quarter, mask) in &self.steps {
            steps[usize::from(hour(*quarter))] += mask.count_ones();
        }
        let mut groups = vec![Vec::new(); 1 + STOP_GROUPS + ROUTE_GROUPS];
        steps.iter().for_each(|n| write_varint(&mut groups[0], u64::from(*n)));

        let add = |cell: &mut Cell, r: &Row| {
            if r.cancelled {
                cell.cancelled += 1;
            } else {
                cell.add(r.delay, r.on_time);
            }
        };
        let mut routes: BTreeMap<&str, BTreeMap<u8, (Cell, Crowding)>> = BTreeMap::new();
        let mut network: BTreeMap<u8, Cell> = BTreeMap::new();
        for rows in self.rows.chunk_by(|a, b| (a.stop, a.route) == (b.stop, b.route)) {
            let mut cells: BTreeMap<u8, Cell> = BTreeMap::new();
            for r in rows {
                add(cells.entry(hour(r.quarter)).or_default(), r);
                if r.main {
                    let route = routes.entry(self.routes.get(r.route)).or_default();
                    add(&mut route.entry(hour(r.quarter)).or_default().0, r);
                    add(network.entry(hour(r.quarter)).or_default(), r);
                }
            }
            let stop = self.stops.get(rows[0].stop);
            let out = &mut groups[1 + group_of(stop, STOP_GROUPS)];
            write_text(out, stop);
            write_text(out, self.routes.get(rows[0].route));
            write_cells(out, &cells);
        }
        for ((quarter, route), reports) in &self.crowding {
            let cell = routes.entry(route).or_default().entry(hour(*quarter)).or_default();
            cell.1.iter_mut().zip(reports).for_each(|(sum, n)| *sum += n);
        }
        write_cells(&mut groups[0], &network);
        for (route, cells) in routes {
            let out = &mut groups[1 + STOP_GROUPS + group_of(route, ROUTE_GROUPS)];
            write_route(out, route, &cells);
        }
        groups
    }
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

fn read_rows(input: &mut &[u8]) -> Option<Vec<(String, String, Row)>> {
    let mut rows = Vec::new();
    while !input.is_empty() {
        let (stop, route) = (read_id(input)?, read_id(input)?);
        let mut minute = 0u16;
        for _ in 0..read_varint(input)? {
            minute = minute.checked_add(u16::try_from(read_varint(input)?).ok()?)?;
            let packed = read_signed(input)?;
            let quarter = u8::try_from(i64::from(minute / 15) + (packed >> 3)).ok()?;
            let cancelled = packed & 2 != 0;
            let row = Row {
                stop: 0,
                route: 0,
                minute,
                quarter,
                main: packed & 1 != 0,
                cancelled,
                on_time: packed & 4 != 0,
                delay: if cancelled { 0 } else { i16::try_from(read_signed(input)?).ok()? },
            };
            rows.push((stop.clone(), route.clone(), row));
        }
    }
    Some(rows)
}

/// Stop, route, and their counters by hour.
type StopCells = (String, String, BTreeMap<u8, Cell>);
/// Counters of a route by hour.
pub type RouteCells = BTreeMap<u8, (Cell, Crowding)>;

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

/// Details of some stops on one day.
pub fn read_stops(path: &Path, day: Day, stops: &[String]) -> Result<(u32, Vec<Timed>)> {
    let file = Groups::open(path, &[DETAIL])?;
    let mut data = DayData::new(day);
    data.read_first(&mut &file.first[..]).context("damaged statistics file")?;
    let steps = data.steps.values().map(|mask| mask.count_ones()).sum();
    let mut found = Vec::new();
    for group in groups_of(stops, STOP_GROUPS) {
        let bytes = file.read(1 + group)?;
        let rows = read_rows(&mut &bytes[..]).context("damaged statistics file")?;
        for (stop, route, row) in rows.into_iter().filter(|(stop, ..)| stops.contains(stop)) {
            let delay = (!row.cancelled).then_some(i32::from(row.delay) * super::cell::DELAY_STEP);
            // Measured on the other side of midnight.
            let shift = match i32::from(row.minute / 15) - i32::from(row.quarter) {
                48.. => -1,
                ..=-48 => 1,
                _ => 0,
            };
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
    file: Groups,
    /// Recorded steps in each hour of the clock.
    pub steps: [u32; 24],
    /// All routes together.
    pub network: BTreeMap<u8, Cell>,
}

impl Hours {
    pub fn open(path: &Path) -> Result<Self> {
        let file = Groups::open(path, &[HOURLY, THIN, MONTH])?;
        let input = &mut &file.first[..];
        let mut steps = [0; 24];
        for step in &mut steps {
            *step = read_u32(input).context("damaged statistics file")?;
        }
        let network = read_cells(input).context("damaged statistics file")?;
        Ok(Self { file, steps, network })
    }

    pub fn magic(&self) -> [u8; 4] {
        self.file.magic
    }

    pub(super) fn route_group(&self, group: usize) -> Result<Vec<(String, RouteCells)>> {
        let bytes = self.file.read(1 + STOP_GROUPS + group)?;
        let (input, mut found) = (&mut &bytes[..], Vec::new());
        while !input.is_empty() {
            found.push(read_route(input).context("damaged statistics file")?);
        }
        Ok(found)
    }

    pub(super) fn stop_group(&self, group: usize) -> Result<Vec<StopCells>> {
        let bytes = self.file.read(1 + group)?;
        let (input, mut found) = (&mut &bytes[..], Vec::new());
        while !input.is_empty() {
            let row = (|| Some((read_id(input)?, read_id(input)?, read_cells(input)?)))();
            found.push(row.context("damaged statistics file")?);
        }
        Ok(found)
    }

    /// Counters of one route by hour.
    pub fn route(&self, id: &str) -> Result<RouteCells> {
        let rows = self.route_group(group_of(id, ROUTE_GROUPS))?;
        Ok(rows.into_iter().find(|(name, _)| name == id).map(|(_, c)| c).unwrap_or_default())
    }

    /// Counters of some stops: stop, route, then hours.
    pub fn stops(&self, ids: &[String]) -> Result<Vec<StopCells>> {
        let mut found = Vec::new();
        for group in groups_of(ids, STOP_GROUPS) {
            found.extend(
                self.stop_group(group)?.into_iter().filter(|(stop, ..)| ids.contains(stop)),
            );
        }
        Ok(found)
    }
}
