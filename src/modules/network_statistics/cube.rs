//! Many small counters in three dimensions, laid out so that they compress well.
//!
//! For each row and each plane (a class of delay), the values of all columns (the
//! days) follow each other. Most are 0, 1 or 2 and look like their neighbours.
//! Measured against sparse cells and separate columns: the smallest files, and
//! the simplest code.

use super::cell::{CLASSES, Cell, PLANES};

#[derive(Clone, Debug, PartialEq)]
pub struct Cube {
    rows: usize,
    planes: usize,
    columns: usize,
    values: Vec<u16>,
}

impl Cube {
    pub fn new(rows: usize, planes: usize, columns: usize) -> Self {
        Self { rows, planes, columns, values: vec![0; rows * planes * columns] }
    }

    fn at(&self, row: usize, plane: usize, column: usize) -> usize {
        (row * self.planes + plane) * self.columns + column
    }

    pub fn get(&self, row: usize, plane: usize, column: usize) -> u32 {
        self.values[self.at(row, plane, column)].into()
    }

    pub fn set(&mut self, row: usize, plane: usize, column: usize, value: u32) {
        let at = self.at(row, plane, column);
        self.values[at] = u16::try_from(value).unwrap_or(u16::MAX);
    }

    pub fn cell(&self, row: usize, column: usize) -> Cell {
        let mut cell = Cell::default();
        self.add_to(&mut cell, row, column);
        cell
    }

    /// Adds a cell to a sum. Needs `PLANES` planes.
    pub fn add_to(&self, sum: &mut Cell, row: usize, column: usize) {
        debug_assert_eq!(self.planes, PLANES);
        let start = self.at(row, 0, column);
        let planes = self.values[start..].iter().step_by(self.columns);
        let targets = sum.delays.iter_mut().chain(std::iter::once(&mut sum.cancelled));
        targets.zip(planes).for_each(|(sum, value)| *sum += u32::from(*value));
    }

    /// Adds some columns of a row to one sum, and each to its own when wanted.
    /// Follows the order of the memory: this is where long periods spend their
    /// time.
    pub fn add_columns(&self, row: usize, columns: &[usize], sum: &mut Cell, each: &mut [Cell]) {
        debug_assert_eq!(self.planes, PLANES);
        let start = self.at(row, 0, 0);
        let planes = self.values[start..].chunks_exact(self.columns).take(PLANES);
        for (plane, values) in planes.enumerate() {
            // Most classes of most lines are empty for a whole month.
            if values.iter().fold(0, |all, value| all | value) == 0 {
                continue;
            }
            let mut total = 0;
            for (at, column) in columns.iter().enumerate() {
                let count = u32::from(values[*column]);
                total += count;
                if let Some(cell) = each.get_mut(at) {
                    *cell.plane(plane) += count;
                }
            }
            *sum.plane(plane) += total;
        }
    }

    pub fn put(&mut self, row: usize, column: usize, cell: &Cell) {
        debug_assert_eq!(self.planes, PLANES);
        for (class, count) in cell.delays.iter().enumerate() {
            self.set(row, class, column, *count);
        }
        self.set(row, CLASSES, column, cell.cancelled);
    }

    /// Takes a row from a cube with the same planes and columns.
    pub fn copy_row(&mut self, row: usize, from: &Self, source: usize) {
        let size = self.planes * self.columns;
        let values = &from.values[source * size..][..size];
        self.values[row * size..][..size].copy_from_slice(values);
    }

    /// Low bytes, then high bytes, which are nearly all zero.
    pub fn write(&self, out: &mut Vec<u8>) {
        out.extend(self.values.iter().map(|value| *value as u8));
        out.extend(self.values.iter().map(|value| (*value >> 8) as u8));
    }

    /// Reads a cube of known size from the front of `input`.
    pub fn read(input: &mut &[u8], rows: usize, planes: usize, columns: usize) -> Option<Self> {
        let size = rows.checked_mul(planes * columns)?;
        let (low, rest) = input.split_at_checked(size)?;
        let (high, rest) = rest.split_at_checked(size)?;
        *input = rest;
        let values = low.iter().zip(high).map(|(l, h)| u16::from_le_bytes([*l, *h])).collect();
        Some(Self { rows, planes, columns, values })
    }

    pub fn rows(&self) -> usize {
        self.rows
    }
}
