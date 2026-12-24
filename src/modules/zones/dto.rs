//! Circles and periods.

use serde::Deserialize;

use super::model::Zone;
use crate::core::http::extract::{Position, clean_label};
use crate::core::http::{ApiError, ApiResult};
use crate::core::random::random_id;
use crate::modules::history::circle::{Circle, MAX_RADIUS, MIN_RADIUS};
use crate::modules::statistics::report::distinct;

const MAX_ROUTES: usize = 50;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneRequest {
    pub center: Position,
    pub radius_meters: f64,
    pub from: i64,
    pub to: i64,
    #[serde(default)]
    routes: Vec<String>,
}

pub fn circle(center: Position, radius: f64) -> ApiResult<Circle> {
    let Position { lat, lon } = center.check()?;
    Circle::new(lat, lon, radius).ok_or_else(|| {
        ApiError::bad_request(format!("radiusMeters must be between {MIN_RADIUS} and {MAX_RADIUS}"))
    })
}

impl ZoneRequest {
    /// The circle and the routes, for a period of at most `longest` seconds.
    pub fn check(&self, longest: i64) -> ApiResult<(Circle, Vec<String>)> {
        let circle = circle(self.center, self.radius_meters)?;
        if self.to < self.from || self.to.saturating_sub(self.from) > longest {
            return Err(ApiError::bad_request(format!(
                "the period must be between 0 and {longest} seconds"
            )));
        }
        let mut routes = distinct(&self.routes);
        if routes.len() > MAX_ROUTES {
            return Err(ApiError::bad_request("at most 50 routes"));
        }
        routes.sort_unstable();
        Ok((circle, routes))
    }
}

/// Every field is needed to create a zone, and optional to change one.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneBody {
    name: Option<String>,
    center: Option<Position>,
    radius_meters: Option<f64>,
}

impl ZoneBody {
    pub fn apply(self, old: Option<Zone>) -> ApiResult<Zone> {
        let missing = || ApiError::bad_request("name, center and radiusMeters are required");
        let name = self.name.or(old.as_ref().map(|z| z.name.clone())).ok_or_else(missing)?;
        let center = self
            .center
            .or(old.as_ref().map(|z| Position { lat: z.lat, lon: z.lon }))
            .ok_or_else(missing)?;
        let radius = self
            .radius_meters
            .or(old.as_ref().map(|z| f64::from(z.radius)))
            .ok_or_else(missing)?
            .round();
        circle(center, radius)?;
        Ok(Zone {
            id: old.map_or_else(random_id, |z| z.id),
            name: clean_label(&name)?,
            // About a metre: more would say nothing more.
            lat: (center.lat * 1e5).round() / 1e5,
            lon: (center.lon * 1e5).round() / 1e5,
            radius: radius as u32,
        })
    }
}
