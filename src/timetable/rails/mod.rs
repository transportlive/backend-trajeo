//! The railway tracks of Belgium, for the operators that publish no shape: a train
//! then follows its rails from station to station, instead of a straight line.
//!
//! The tracks come from the open data of Infrabel (`geosporen`, CC0). They change
//! a few times a year at most, so a compact copy travels with the program: no more
//! service to depend on. `build-tracks` makes it again.

mod graph;
mod search;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

pub use graph::Rails;

use crate::core::geo::{Point5, decode_shape, encode_shape, read_varint, simplify, write_varint};

/// The copy that travels with the program.
pub static BELGIUM: &[u8] = include_bytes!("../../../config/railway-tracks.bin");

const SIMPLIFY_METERS: f64 = 2.0;
/// Far above the 3 MB of Belgium.
const MAX_BYTES: usize = 32 << 20;

/// Each track from one of its ends to the other.
pub type Tracks = Vec<Vec<Point5>>;

#[derive(Deserialize)]
struct Collection {
    features: Vec<Feature>,
}

#[derive(Deserialize)]
struct Feature {
    geometry: Option<Geometry>,
    properties: Properties,
}

#[derive(Deserialize)]
struct Properties {
    exploitation: String,
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "coordinates")]
enum Geometry {
    LineString(Vec<Vec<f64>>),
    MultiLineString(Vec<Vec<Vec<f64>>>),
    #[serde(other, deserialize_with = "ignored")]
    Other,
}

fn ignored<'de, D: serde::Deserializer<'de>>(source: D) -> std::result::Result<(), D::Error> {
    serde::de::IgnoredAny::deserialize(source).map(|_| ())
}

/// Reads the GeoJSON export, in degrees, and keeps the tracks in service.
pub fn from_geojson(text: &[u8]) -> Result<Tracks> {
    let collection: Collection = serde_json::from_slice(text).context("not the export expected")?;
    let mut tracks = Tracks::new();
    for feature in collection.features {
        if feature.properties.exploitation != "In operation" {
            continue;
        }
        let lines = match feature.geometry {
            Some(Geometry::LineString(line)) => vec![line],
            Some(Geometry::MultiLineString(lines)) => lines,
            _ => continue,
        };
        for line in lines {
            let point = |p: &Vec<f64>| match p[..] {
                [lon, lat, ..] if (49.0..52.0).contains(&lat) && (2.0..7.0).contains(&lon) => {
                    Ok(Point5::from_degrees(lat, lon))
                }
                _ => anyhow::bail!("a track is not in Belgium, or not in degrees"),
            };
            let mut line = line.iter().map(point).collect::<Result<Vec<_>>>()?;
            line.dedup();
            if line.len() > 1 {
                tracks.push(simplify(&line, SIMPLIFY_METERS));
            }
        }
    }
    ensure!(!tracks.is_empty(), "no track in service");
    Ok(tracks)
}

pub fn pack(tracks: &Tracks) -> Result<Vec<u8>> {
    let mut all = Vec::new();
    for track in tracks {
        let mut bytes = Vec::new();
        encode_shape(track, &mut bytes);
        write_varint(&mut all, bytes.len() as u64);
        all.extend(bytes);
    }
    Ok(zstd::bulk::compress(&all, 19)?)
}

pub fn unpack(packed: &[u8]) -> Result<Tracks> {
    let all = zstd::bulk::decompress(packed, MAX_BYTES).context("damaged tracks")?;
    let mut rest = &all[..];
    let mut tracks = Tracks::new();
    while !rest.is_empty() {
        let length = read_varint(&mut rest).context("damaged tracks")? as usize;
        let (track, after) = rest.split_at_checked(length).context("damaged tracks")?;
        tracks.push(decode_shape(track));
        rest = after;
    }
    ensure!(tracks.iter().all(|t| t.len() > 1), "damaged tracks");
    Ok(tracks)
}
