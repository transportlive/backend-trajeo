//! The period that can be shown. The frames themselves are binary: see `film`.

use serde_json::{Value, json};

use super::model::STEP_SECONDS;

pub fn range(range: Option<(i64, i64)>, demo: bool, film: &str) -> Value {
    json!({
        "from": range.map(|r| r.0),
        "to": range.map(|r| r.1),
        "stepSeconds": STEP_SECONDS,
        "demo": demo,
        "film": film,
    })
}
