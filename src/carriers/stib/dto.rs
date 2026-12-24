//! The operator's own format: tables whose cells hold JSON written as text.
//! Every list and every text is bounded.

use std::borrow::Cow;

use anyhow::Result;
use serde::Deserialize;

use crate::core::json::{at_most, list};

/// A line has some tens of vehicles, a stop two passages.
const MAX_CELL_BYTES: usize = 200_000;
const MAX_ROWS: usize = 20_000;

/// The key `results` is required: an error page has none.
#[derive(Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
pub struct Table<T> {
    #[serde(deserialize_with = "at_most::<_, _, MAX_ROWS>")]
    pub results: Vec<T>,
}

#[derive(Deserialize)]
pub struct LineRow<'a> {
    #[serde(borrow)]
    pub lineid: Cow<'a, str>,
    #[serde(borrow)]
    pub vehiclepositions: Cow<'a, str>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VehicleItem {
    /// Stop where the vehicle ends its trip.
    #[serde(default)]
    pub direction_id: String,
    /// Metres since `point_id`.
    pub distance_from_point: f64,
    /// Last stop reached.
    pub point_id: String,
}

#[derive(Deserialize)]
pub struct WaitingRow<'a> {
    #[serde(borrow)]
    pub pointid: Cow<'a, str>,
    #[serde(borrow)]
    pub lineid: Cow<'a, str>,
    #[serde(borrow)]
    pub passingtimes: Cow<'a, str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PassingItem {
    /// ISO 8601 with its offset.
    pub expected_arrival_time: String,
    #[serde(default)]
    pub message: Option<Words>,
}

/// One text in several languages.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Words {
    pub fr: Option<String>,
    pub nl: Option<String>,
    pub en: Option<String>,
    pub de: Option<String>,
}

#[derive(Deserialize)]
pub struct InformationRow<'a> {
    #[serde(borrow)]
    pub id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    pub content: Cow<'a, str>,
    #[serde(borrow, default)]
    pub lines: Cow<'a, str>,
    #[serde(borrow, default)]
    pub points: Cow<'a, str>,
}

#[derive(Deserialize)]
pub struct Content {
    #[serde(default, deserialize_with = "at_most::<_, _, 5>")]
    pub text: Vec<Words>,
}

#[derive(Deserialize)]
pub struct Reference {
    pub id: String,
}

/// Reads a table. The rows that cannot be read are left out: one bad cell must
/// not hide the others.
pub fn table<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<Vec<T>> {
    let table: Table<&serde_json::value::RawValue> = serde_json::from_slice(bytes)?;
    let rows = table.results.into_iter();
    Ok(rows.filter_map(|row| serde_json::from_str(row.get()).ok()).collect())
}

/// The list inside a cell; empty when it cannot be read.
pub fn cell<'a, T: Deserialize<'a>>(text: &'a str, most: usize) -> Vec<T> {
    if text.len() > MAX_CELL_BYTES {
        return Vec::new();
    }
    list(text, most).unwrap_or_default()
}
