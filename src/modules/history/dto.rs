//! A period of the past to show.

use serde::Deserialize;

use super::recorder::{MAX_RANGE, RangeQuery};
use crate::carriers::Registry;
use crate::core::http::extract::{parse_bbox, parse_ids};
use crate::core::http::{ApiError, ApiResult};
use crate::modules::network::model::Selection;

#[derive(Deserialize)]
pub struct Params {
    from: i64,
    to: i64,
    step: Option<i64>,
    bbox: Option<String>,
    routes: Option<String>,
    carriers: Option<String>,
    kinds: Option<String>,
}

impl Params {
    pub fn check(&self, registry: &Registry) -> ApiResult<RangeQuery> {
        if self.to < self.from || self.to.saturating_sub(self.from) > MAX_RANGE {
            return Err(ApiError::bad_request("the range must be between 0 and 30 minutes"));
        }
        let carriers = parse_ids(self.carriers.as_deref())?;
        let kinds = parse_ids(self.kinds.as_deref())?;
        Ok(RangeQuery {
            from: self.from,
            to: self.to,
            step: self.step.unwrap_or(1).clamp(1, MAX_RANGE),
            bbox: parse_bbox(self.bbox.as_deref())?,
            circle: None,
            routes: parse_ids(self.routes.as_deref())?,
            selection: Selection::new(registry, &carriers, &kinds)?,
        })
    }
}
