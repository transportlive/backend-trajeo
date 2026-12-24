//! Figures of the widgets.

use serde::Serialize;
use serde_json::{Value, json};

use super::model::WidgetType;
use crate::modules::statistics::response::Coverage;

#[derive(Serialize)]
pub struct WidgetResult {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: WidgetType,
    pub coverage: Option<Coverage>,
    /// The carrier gives what this figure needs.
    pub available: bool,
    pub sample: u64,
    pub data: Option<Value>,
}

pub fn data(feed_time: i64, demo: bool, widgets: &[WidgetResult]) -> Value {
    json!({"feedTime": feed_time, "demo": demo, "widgets": widgets})
}
