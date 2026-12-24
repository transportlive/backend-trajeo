//! A commute as its owner sees it.

use serde::Serialize;

use super::model::Commute;
use crate::core::http::extract::{clock_text, week_days};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommuteView {
    pub id: String,
    pub name: String,
    pub from_stop_id: String,
    pub to_stop_id: String,
    pub route_ids: Vec<String>,
    pub days: Vec<u8>,
    pub between: [Option<String>; 2],
}

impl From<&Commute> for CommuteView {
    fn from(commute: &Commute) -> Self {
        Self {
            id: commute.id.clone(),
            name: commute.name.clone(),
            from_stop_id: commute.from_stop.clone(),
            to_stop_id: commute.to_stop.clone(),
            route_ids: commute.routes.clone(),
            days: week_days(commute.days),
            between: [commute.from_minute, commute.to_minute].map(|m| clock_text(Some(m))),
        }
    }
}
