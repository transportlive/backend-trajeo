//! Figures of the widgets.

use serde::Serialize;

use super::model::{Widget, WidgetType};
use crate::modules::statistics::model::{Answer, CommuteReport, Coverage, DayCount, HourCount};
use crate::modules::statistics::response::AreaView;

#[derive(Serialize)]
pub struct WidgetResult {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: WidgetType,
    pub coverage: Option<Coverage>,
    /// The carrier gives what this figure needs.
    pub available: bool,
    pub sample: u64,
    pub data: Option<WidgetFigures>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardData {
    pub feed_time: i64,
    pub demo: bool,
    pub widgets: Vec<WidgetResult>,
}

/// The widgets as they were saved.
#[derive(Serialize)]
pub struct WidgetList {
    pub widgets: Vec<Widget>,
}

/// What a widget shows. Its type is in the result around it.
#[derive(Serialize)]
#[serde(untagged)]
pub enum WidgetFigures {
    Statistics(Answer),
    Commute(CommuteReport),
    Disruptions(DisruptionFigures),
    Zone(ZoneFigures),
    Contributions(ContributionFigures),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteDisruption {
    pub route_id: String,
    pub cancelled: u32,
    pub alerts: usize,
}

#[derive(Serialize)]
pub struct DisruptionFigures {
    pub cancelled: u32,
    pub alerts: usize,
    pub routes: Vec<RouteDisruption>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneFigures {
    pub carriers: Vec<&'static str>,
    pub zone: AreaView,
    pub passages: u64,
    pub median_delay: Option<i32>,
    pub hours: Vec<HourCount>,
    pub days: Vec<DayCount>,
}

/// The user's own counters.
#[derive(Serialize)]
pub struct ContributionFigures {
    pub reports: i64,
    pub confirmed: i64,
    pub confirmations: i64,
    pub points: i64,
}
