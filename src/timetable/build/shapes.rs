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
                t.shape_bytes.extend_from_slice(bytes);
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
