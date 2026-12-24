//! A journey to plan.

use serde::Deserialize;

use super::itinerary::{DEFAULT_WALK_METERS, MAX_WALK_METERS};
use super::model::{Position, Request};
use crate::carriers::Registry;
use crate::core::http::{ApiError, ApiResult};
use crate::modules::network::model::Selection;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanBody {
    from: Position,
    to: Position,
    time: Option<i64>,
    #[serde(default)]
    arrive_by: bool,
    max_walk_meters: Option<u32>,
    carriers: Option<Vec<String>>,
    kinds: Option<Vec<String>>,
}

impl PlanBody {
    pub fn check(self, now: i64, registry: &Registry) -> ApiResult<Request> {
        if !self.from.is_valid() || !self.to.is_valid() {
            return Err(ApiError::bad_request("invalid coordinates"));
        }
        let walk = self.max_walk_meters.unwrap_or(DEFAULT_WALK_METERS).min(MAX_WALK_METERS);
        let list = |names: Option<Vec<String>>| names.unwrap_or_default();
        let selection = Selection::new(registry, &list(self.carriers), &list(self.kinds))?;
        Ok(Request {
            from: self.from,
            to: self.to,
            time: self.time.unwrap_or(now),
            arrive_by: self.arrive_by,
            max_walk_meters: walk,
            selection,
        })
    }
}
