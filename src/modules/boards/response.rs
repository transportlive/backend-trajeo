//! Boards for their owner, and what a screen receives.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Serialize, Serializer};
use serde_json::value::RawValue;

use super::model::{Board, Content, Language, Theme};
use super::televisions::response::TelevisionView;
use crate::core::time::format_day;

/// The JSON as it was written once for all.
fn written<S: Serializer>(data: &Arc<RawValue>, serializer: S) -> Result<S::Ok, S::Error> {
    data.as_ref().serialize(serializer)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkView {
    created_at: i64,
    last_used_date: Option<String>,
    /// A screen asked for the board less than a minute ago.
    on: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardView {
    id: String,
    name: String,
    content: Content,
    created_at: i64,
    updated_at: i64,
    link: Option<LinkView>,
    televisions: Vec<TelevisionView>,
}

impl BoardView {
    pub fn new(board: Board, on: bool, televisions: Vec<TelevisionView>) -> Self {
        let last_used_date = board.link_used.map(format_day);
        Self {
            id: board.id,
            name: board.name,
            content: board.content,
            created_at: board.created_at,
            updated_at: board.updated_at,
            link: board.link_created_at.map(|at| LinkView { created_at: at, last_used_date, on }),
            televisions,
        }
    }
}

#[derive(Serialize)]
pub struct BoardList {
    pub items: Vec<BoardView>,
    /// How many this kind of account may have.
    pub limit: u32,
}

/// The only answer that holds the secret.
#[derive(Serialize)]
pub struct NewLink {
    pub secret: String,
    pub board: BoardView,
}

/// What a screen shows. `data` is the same for all the boards that ask the same.
#[derive(Serialize)]
pub struct Shown {
    pub name: String,
    pub theme: Theme,
    pub language: Language,
    #[serde(serialize_with = "written")]
    pub data: Arc<RawValue>,
}

/// The data alone, for the preview of a board.
#[derive(Serialize)]
pub struct Preview {
    #[serde(serialize_with = "written")]
    pub data: Arc<RawValue>,
}

/// `L` = a line and `D` = a departure, `P` = figures of a week, described by their
/// own modules.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Data<L, D, P> {
    #[serde(rename = "type")]
    pub kind: &'static str,
    /// By the clock of the service.
    pub time: i64,
    pub feed_time: i64,
    pub demo: bool,
    /// Carriers without fresh data now: their times are those of the timetable.
    pub silent_carriers: Vec<&'static str>,
    /// Lines and stops of the board that left the timetable.
    pub missing: usize,
    /// Those named below.
    pub lines: Vec<L>,
    pub stops: Vec<StopName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub departures: Option<Vec<D>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vehicles: Option<Vehicles>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delays: Option<Delays>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<Cancelled>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detours: Option<Detours>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alerts: Option<Alerts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub punctuality: Option<Vec<Punctuality<P>>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StopName {
    pub id: String,
    pub name: String,
    /// From the centre of the area, in a straight line.
    pub distance_meters: Option<u32>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Vehicles {
    pub total: u32,
    /// At a place computed by us, not measured.
    pub estimated: u32,
    /// Inside the area, when the board has one.
    pub near: Option<u32>,
    pub by_carrier: Vec<CarrierCount>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CarrierCount {
    pub carrier_id: &'static str,
    pub vehicles: u32,
}

/// Vehicles by delay, among those whose delay is known.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Delays {
    pub known: u32,
    pub early: u32,
    pub on_time: u32,
    pub late: u32,
    pub very_late: u32,
    /// The lines with the most late vehicles.
    pub lines: Vec<LineDelay>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineDelay {
    pub route_id: String,
    pub vehicles: u32,
    pub late: u32,
    pub median_delay: i32,
}

#[derive(Serialize)]
pub struct Cancelled {
    /// Trips of today.
    pub count: usize,
    /// The next ones.
    pub items: Vec<CancelledTrip>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelledTrip {
    pub route_id: String,
    pub headsign: String,
    pub from: String,
    pub scheduled: i64,
}

#[derive(Serialize)]
pub struct Detours {
    pub count: usize,
    pub items: Vec<DetourItem>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetourItem {
    pub id: String,
    pub since: i64,
    pub route_ids: Vec<String>,
    /// Names, some of them.
    pub missed_stops: Vec<String>,
    pub missed_count: usize,
}

#[derive(Serialize)]
pub struct Alerts {
    pub count: usize,
    pub items: Vec<AlertItem>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertItem {
    pub id: String,
    pub carrier_id: &'static str,
    pub header: String,
    pub language: Option<String>,
    /// By language, for a screen that shows them in turn.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<&'static str, String>,
    /// Those of the board, some of them.
    pub route_ids: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Punctuality<P> {
    pub carrier_id: Option<String>,
    pub route_id: Option<String>,
    #[serde(flatten)]
    pub week: P,
}
