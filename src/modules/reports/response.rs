//! What the reporter sees at once, and the progress of a user.

use serde_json::{Value, json};

use super::bodies::Body;
use super::crowding::Summary;
use super::model::Progress;
use super::progress::{badges, level};

pub fn crowding(handle: u32, summary: Summary, checked: bool) -> Value {
    json!({"vehicleHandle": handle, "crowding": summary, "positionChecked": checked})
}

pub fn body(handle: u32, body: Body, checked: bool) -> Value {
    json!({"vehicleHandle": handle, "body": body.view(), "positionChecked": checked})
}

pub fn progress(counters: &Progress, photos: usize, models: usize) -> Value {
    let (level, next) = level(counters.points);
    json!({
        "points": counters.points,
        "level": level,
        "nextLevelAt": next,
        "badges": badges(counters, photos, models),
    })
}
