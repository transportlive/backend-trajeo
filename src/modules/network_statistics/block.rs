//! The file of a month.
//!
//! Part 0: which days, who was observed when. Part 1: the network by carrier,
//! kind, hour and day. Part 2: the names of the lines, so that the file can be
//! read alone. Then the lines by groups of 64: each day, what has no date, and
//! the hours of the whole month.
//!
//! The month in progress has the same form. It becomes final once, a few minutes
//! after the end of the month, and never changes again.

use std::collections::BTreeMap;
use std::path::Path;

use super::cell::{Cell, PLANES, Tally, protect, protect_hours};
use super::container::{Container, assemble, read_size, read_text, write_text};
use super::cube::Cube;
use super::day::{DayTotals, HOUR_ROWS};
use super::directory::Directory;
use super::model::Series;
use crate::core::files::{ReadError, ReadResult, compress, intact};
use crate::core::geo::{read_signed, read_varint, write_signed, write_varint};
use crate::core::time::Day;

pub const GROUP: u32 = 64;
const DAYS: usize = 31;
const HOURS: usize = 24;
/// Measured trips, and those on time.
const TALLIES: usize = 2;
const FIRST_GROUP: usize = 3;
/// Written every day, then once for good.
const QUICK: i32 = 6;
const SMALLEST: i32 = 19;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    pub month: Day,
    pub closed: bool,
    /// One bit for each day that was added.
    pub days: u32,
    pub series: Vec<Series>,
    /// Observed steps by carrier, then day and hour.
    pub seen: Vec<(String, Vec<u8>)>,
}

impl Head {
    pub fn has(&self, day: Day) -> bool {
        (0..DAYS as Day).contains(&(day - self.month)) && self.days & 1 << (day - self.month) != 0
    }

    /// Steps in which a carrier was observed on a day.
    pub fn steps(&self, carrier: usize, day: Day) -> u32 {
        let start = (day - self.month) as usize * HOURS;
        self.seen[carrier].1[start..start + HOURS].iter().map(|steps| u32::from(*steps)).sum()
    }

    fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_signed(&mut out, self.month.into());
        out.push(self.closed.into());
        write_varint(&mut out, self.days.into());
        write_varint(&mut out, self.series.len() as u64);
        for series in &self.series {
            write_text(&mut out, &series.carrier);
            write_text(&mut out, &series.kind);
        }
        write_varint(&mut out, self.seen.len() as u64);
        for (carrier, steps) in &self.seen {
            write_text(&mut out, carrier);
            out.extend(steps);
        }
        out
    }

    fn read(input: &mut &[u8]) -> Option<Self> {
        let month = Day::try_from(read_signed(input)?).ok()?;
        let (closed, rest) = input.split_first()?;
        *input = rest;
        let days = u32::try_from(read_varint(input)?).ok()?;
        let count = read_size(input)?;
        let series = (0..count)
            .map(|_| Some(Series { carrier: read_text(input)?, kind: read_text(input)? }))
            .collect::<Option<_>>()?;
        let mut seen = Vec::new();
        for _ in 0..read_size(input)? {
            let carrier = read_text(input)?;
            let (steps, rest) = input.split_at_checked(DAYS * HOURS)?;
            *input = rest;
            seen.push((carrier, steps.to_vec()));
        }
        Some(Self { month, closed: *closed != 0, days, series, seen })
    }
}

/// Up to 64 lines.
pub struct Lines {
    pub numbers: Vec<u32>,
    days: Cube,
    /// Trips of the days on which the line had too few to be kept with a date.
    rest: Cube,
    hours: Cube,
}

impl Lines {
    fn new(numbers: Vec<u32>) -> Self {
        let rows = numbers.len();
        Self {
            numbers,
            days: Cube::new(rows, PLANES, DAYS),
            rest: Cube::new(rows, PLANES, 1),
            hours: Cube::new(rows, TALLIES, HOURS),
        }
    }

    fn write(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_varint(&mut out, self.numbers.len() as u64);
        let mut last = 0;
        for number in &self.numbers {
            write_varint(&mut out, u64::from(number - last));
            last = *number;
        }
        [&self.days, &self.rest, &self.hours].into_iter().for_each(|cube| cube.write(&mut out));
        out
    }

    fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() {
            return Some(Self::new(Vec::new()));
        }
        let input = &mut &bytes[..];
        let rows = read_size(input).filter(|rows| *rows <= GROUP as usize)?;
        let mut last = 0u32;
        let mut numbers = Vec::with_capacity(rows);
        for _ in 0..rows {
            last = last.checked_add(u32::try_from(read_varint(input)?).ok()?)?;
            numbers.push(last);
        }
        let days = Cube::read(input, rows, PLANES, DAYS)?;
        let rest = Cube::read(input, rows, PLANES, 1)?;
        let hours = Cube::read(input, rows, TALLIES, HOURS)?;
        Some(Self { numbers, days, rest, hours })
    }

    pub fn row(&self, number: u32) -> Option<usize> {
        self.numbers.binary_search(&number).ok()
    }

    /// Adds days (from 0) to a sum, and each to its own cell when wanted.
    pub fn add_days(&self, row: usize, days: &[usize], sum: &mut Cell, each: &mut [Cell]) {
        self.days.add_columns(row, days, sum, each);
    }

    pub fn add_rest(&self, sum: &mut Cell, row: usize) {
        self.rest.add_to(sum, row, 0);
    }

    pub fn hour(&self, row: usize, hour: usize) -> Tally {
        [self.hours.get(row, 0, hour), self.hours.get(row, 1, hour)]
    }

    fn add_hours(&mut self, row: usize, hours: &[Tally; HOURS]) {
        for (hour, tally) in hours.iter().enumerate() {
            for (plane, count) in tally.iter().enumerate() {
                let sum = self.hours.get(row, plane, hour) + count;
                self.hours.set(row, plane, hour, sum);
            }
        }
    }

    /// Erases for good what is too small.
    fn protect(&mut self) {
        for row in 0..self.numbers.len() {
            let mut days: Vec<Cell> = (0..DAYS).map(|day| self.days.cell(row, day)).collect();
            let mut rest = self.rest.cell(row, 0);
            protect(&mut days, &mut rest);
            days.iter().enumerate().for_each(|(day, cell)| self.days.put(row, day, cell));
            self.rest.put(row, 0, &rest);
            let mut hours: [Tally; HOURS] = std::array::from_fn(|hour| self.hour(row, hour));
            protect_hours(&mut hours);
            for (hour, tally) in hours.iter().enumerate() {
                self.hours.set(row, 0, hour, tally[0]);
                self.hours.set(row, 1, hour, tally[1]);
            }
        }
    }
}

pub struct Block {
    container: Container,
    pub head: Head,
}

fn network_rows(series: usize) -> usize {
    series * HOUR_ROWS
}

impl Block {
    pub fn open(path: &Path) -> ReadResult<Self> {
        let container = Container::open(path)?;
        let head = container.read(0)?;
        let head = Head::read(&mut &head[..]).ok_or(ReadError::Damaged("head"))?;
        Ok(Self { container, head })
    }

    /// A row for each series and hour, a column for each day.
    pub fn network(&self) -> ReadResult<Cube> {
        let bytes = self.container.read(1)?;
        let cube = Cube::read(&mut &bytes[..], network_rows(self.head.series.len()), PLANES, DAYS);
        cube.ok_or(ReadError::Damaged("network"))
    }

    pub fn directory(&self) -> ReadResult<Directory> {
        Directory::read(&self.container.read(2)?)
    }

    pub fn groups(&self) -> u32 {
        self.container.len().saturating_sub(FIRST_GROUP) as u32
    }

    /// Lines 64 x `group` and following.
    pub fn lines(&self, group: u32) -> ReadResult<Lines> {
        let bytes = self.container.read(FIRST_GROUP + group as usize)?;
        Lines::read(&bytes).ok_or(ReadError::Damaged("lines"))
    }

    /// The final file of a month that is over.
    pub fn close(&self) -> ReadResult<Vec<u8>> {
        intact(!self.head.closed, "already final")?;
        let head = Head { closed: true, ..self.head.clone() };
        let mut parts = vec![compress(&head.write(), SMALLEST)?];
        for part in 1..FIRST_GROUP {
            parts.push(compress(&self.container.read(part)?, SMALLEST)?);
        }
        for group in 0..self.groups() {
            let mut lines = self.lines(group)?;
            if lines.numbers.is_empty() {
                parts.push(Vec::new());
                continue;
            }
            lines.protect();
            parts.push(compress(&lines.write(), SMALLEST)?);
        }
        Ok(assemble(&parts))
    }
}

/// The file of the month in progress with one more day. One group of lines after
/// the other: the whole month never is in memory.
pub fn with_day(
    old: Option<&Block>,
    month: Day,
    mut totals: DayTotals,
    directory: &Directory,
) -> ReadResult<Vec<u8>> {
    let column = (totals.day - month) as usize;
    let mut head = old.map_or(Head { month, ..Head::default() }, |block| block.head.clone());
    let small = totals.separate();
    head.days |= 1 << column;
    for (carrier, steps) in &totals.seen {
        let at = head.seen.iter().position(|(c, _)| c == carrier).unwrap_or_else(|| {
            head.seen.push((carrier.clone(), vec![0; DAYS * HOURS]));
            head.seen.len() - 1
        });
        head.seen[at].1[column * HOURS..][..HOURS].copy_from_slice(steps);
    }

    let known = head.series.len();
    let added = totals.network.keys().filter(|series| !head.series.contains(series));
    let added: Vec<Series> = added.cloned().collect();
    head.series.extend(added);
    let mut network = Cube::new(network_rows(head.series.len()), PLANES, DAYS);
    if let Some(block) = old {
        let before = block.network()?;
        (0..network_rows(known)).for_each(|row| network.copy_row(row, &before, row));
    }
    for (at, series) in head.series.iter().enumerate() {
        for (row, cell) in totals.network.get(series).into_iter().flatten().enumerate() {
            network.put(at * HOUR_ROWS + row, column, cell);
        }
    }
    let mut bytes = Vec::new();
    network.write(&mut bytes);
    let mut parts = vec![
        compress(&head.write(), QUICK)?,
        compress(&bytes, QUICK)?,
        compress(&directory.write(), QUICK)?,
    ];

    let mut by_group: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for number in totals.lines.keys() {
        by_group.entry(number / GROUP).or_default().push(*number);
    }
    let last = by_group.keys().last().map_or(0, |group| group + 1);
    for group in 0..old.map_or(0, Block::groups).max(last) {
        let before = match old {
            Some(block) => block.lines(group)?,
            None => Lines::new(Vec::new()),
        };
        let mut numbers = before.numbers.clone();
        numbers.extend(by_group.get(&group).into_iter().flatten());
        numbers.sort_unstable();
        numbers.dedup();
        if numbers.is_empty() {
            parts.push(Vec::new());
            continue;
        }
        let mut lines = Lines::new(numbers);
        for (source, number) in before.numbers.iter().enumerate() {
            let Some(row) = lines.row(*number) else { continue };
            lines.days.copy_row(row, &before.days, source);
            lines.rest.copy_row(row, &before.rest, source);
            lines.hours.copy_row(row, &before.hours, source);
        }
        for number in by_group.get(&group).into_iter().flatten() {
            let (Some(row), Some(line)) = (lines.row(*number), totals.lines.get(number)) else {
                continue;
            };
            lines.days.put(row, column, &line.cell);
            lines.add_hours(row, &line.hours);
            if let Some(cell) = small.get(number) {
                let mut rest = lines.rest.cell(row, 0);
                rest.merge(cell);
                lines.rest.put(row, 0, &rest);
            }
        }
        parts.push(compress(&lines.write(), QUICK)?);
    }
    Ok(assemble(&parts))
}
