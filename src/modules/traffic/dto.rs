//! Query strings.

use serde::Deserialize;

use crate::core::geo::BBox;
use crate::core::http::{ApiError, ApiResult};

#[derive(Deserialize)]
pub struct Area {
    bbox: String,
    zoom: Option<f64>,
}

impl Area {
    /// The area, and how far the lines may stray from the street, in metres: less
    /// than two pixels.
    pub fn check(&self) -> ApiResult<(BBox, f64)> {
        let area = BBox::parse(&self.bbox)
            .ok_or_else(|| ApiError::bad_request("bbox must be west,south,east,north"))?;
        let zoom = self.zoom.unwrap_or(16.0);
        if !(0.0..=24.0).contains(&zoom) {
            return Err(ApiError::bad_request("zoom must be 0 to 24"));
        }
        let tolerance = match zoom {
            z if z < 9.0 => 300.0,
            z if z < 11.0 => 80.0,
            z if z < 13.0 => 20.0,
            _ => 0.0,
        };
        Ok((area, tolerance))
    }
}
