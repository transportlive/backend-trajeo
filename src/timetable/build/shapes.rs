//! Lines on the map, simplified and stored once.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use bytemuck::{Pod, Zeroable};

use super::Report;
use super::source::{Limits, Source, read_table};
use super::spill::Spill;
use crate::core::geo::{Point5, encode_shape, simplify};
use crate::timetable::model::{NONE, Timetable};
use crate::timetable::rails::{Rails, unpack};

const SIMPLIFY_METERS: f64 = 5.0;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct RawPoint {
    shape: u32,
    sequence: u32,
    lat: i32,
    lon: i32,
}

/// Shape of each id of the feed, as an index in the timetable.
pub(super) type Shapes = HashMap<Vec<u8>, u32>;

/// The rows are neither sorted nor contiguous.
pub(super) fn read_shapes(
    source: &mut dyn Source,
    limits: Limits,
    spill: Option<&Path>,
    t: &mut Timetable,
    report: &mut Report,
) -> Result<Shapes> {
    let mut index: Shapes = HashMap::new();
    let mut points = Spill::<RawPoint>::new(spill, "shapes")?;
    let mut last: (Vec<u8>, u32) = (Vec::new(), NONE);
    let columns = ["shape_id", "shape_pt_sequence", "shape_pt_lat", "shape_pt_lon"];
    read_table((source, limits), "shapes.txt", &columns, |row| {
        let id = row.bytes(0);
        if last.1 == NONE || last.0 != id {
            let next = index.len() as u32;
            last = (id.to_vec(), *index.entry(id.to_vec()).or_insert(next));
        }
        let point = Point5::from_degrees(
            row.number(2).context("bad latitude")?,
            row.number(3).context("bad longitude")?,
        );
        let sequence = row.number(1).context("bad sequence")?;
        let point = RawPoint { shape: last.1, sequence, lat: point.lat, lon: point.lon };
        points.push(point.shape, point)
    })?;
    let mut stored: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut slots = vec![NONE; index.len()];
    points.read(|mut points| {
        points.sort_unstable_by_key(|p| (p.shape, p.sequence));
        report.shape_points += points.len();
        for group in points.chunk_by(|a, b| a.shape == b.shape) {
            let line: Vec<Point5> =
                group.iter().map(|p| Point5 { lat: p.lat, lon: p.lon }).collect();
            let kept = simplify(&line, SIMPLIFY_METERS);
            let mut bytes = Vec::new();
            encode_shape(&kept, &mut bytes);
            let next = stored.len() as u32;
            let slot = *stored.entry(bytes).or_insert_with_key(|bytes| {
                t.shape_bytes.extend(bytes);
                t.shape_ends.push(t.shape_bytes.len() as u32);
                report.kept_points += kept.len();
                next
            });
            slots[group[0].shape as usize] = slot;
        }
        Ok(())
    })?;
    for slot in index.values_mut() {
        *slot = slots[*slot as usize];
    }
    Ok(index)
}

/// The ways of the trains along the rails, each found once.
pub(super) struct RailShapes {
    rails: Rails,
    known: HashMap<Vec<(i32, i32)>, u32>,
    /// By their bytes: a fast train and a slow one share their line.
    stored: HashMap<Vec<u8>, u32>,
}

impl RailShapes {
    pub(super) fn new(packed: &[u8], t: &Timetable) -> Result<Self> {
        let rails = Rails::new(unpack(packed)?, t.stops.iter().map(|stop| stop.point()));
        Ok(Self { rails, known: HashMap::new(), stored: HashMap::new() })
    }

    /// Shape of a train through some stops; `NONE` when it is not on known rails.
    pub(super) fn shape(&mut self, stops: &[Point5], t: &mut Timetable) -> u32 {
        let key = stops.iter().map(|p| (p.lat, p.lon)).collect();
        *self.known.entry(key).or_insert_with(|| {
            let Some(line) = self.rails.way(stops) else { return NONE };
            let mut bytes = Vec::new();
            encode_shape(&line, &mut bytes);
            *self.stored.entry(bytes).or_insert_with_key(|bytes| {
                t.shape_bytes.extend(bytes);
                t.shape_ends.push(t.shape_bytes.len() as u32);
                t.shape_ends.len() as u32 - 1
            })
        })
    }
}
