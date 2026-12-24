//! What someone types may be their home: it arrives in a body, never in a URL,
//! and nothing here writes it anywhere.

use serde::Deserialize;

use crate::core::http::extract::Position;
use crate::core::http::{ApiError, ApiResult};

const MAX_QUERY_CHARS: usize = 200;
const DEFAULT_LIMIT: usize = 8;
const MAX_LIMIT: usize = 20;

#[derive(Deserialize)]
pub struct Search {
    pub query: String,
    near: Option<Position>,
    limit: Option<usize>,
}

impl Search {
    /// The position and the number of results.
    pub fn check(&self) -> ApiResult<(Option<(f64, f64)>, usize)> {
        if self.query.chars().count() > MAX_QUERY_CHARS {
            return Err(ApiError::bad_request("the query is too long"));
        }
        let near = self.near.map(Position::check).transpose()?.map(|p| (p.lat, p.lon));
        Ok((near, self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)))
    }
}
