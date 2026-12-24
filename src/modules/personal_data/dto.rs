//! What confirms a deletion.

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deletion {
    pub current_password: Option<String>,
}
