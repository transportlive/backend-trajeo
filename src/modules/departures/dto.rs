//! How many departures.

use serde::Deserialize;

#[derive(Deserialize)]
pub struct Limit {
    limit: Option<usize>,
}

impl Limit {
    pub fn get(&self) -> usize {
        self.limit.unwrap_or(20).clamp(1, 100)
    }
}
