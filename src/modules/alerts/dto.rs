//! Which alerts, in which language.

use serde::Deserialize;

use crate::carriers::Registry;
use crate::carriers::model::Alert;
use crate::carriers::selection::Selection;
use crate::core::http::extract::{parse_cursor, parse_ids};
use crate::core::http::{ApiError, ApiResult};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertFilter {
    pub route_id: Option<String>,
    pub stop_id: Option<String>,
    carriers: Option<String>,
    kinds: Option<String>,
    state: Option<String>,
    lang: Option<String>,
    cursor: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub struct Language {
    lang: Option<String>,
}

impl Language {
    pub fn code(&self) -> &str {
        self.lang.as_deref().unwrap_or("fr")
    }
}

#[derive(Deserialize)]
pub struct RouteChoice {
    routes: Option<String>,
}

impl RouteChoice {
    pub fn ids(&self) -> ApiResult<Vec<String>> {
        let ids = parse_ids(self.routes.as_deref())?;
        if ids.is_empty() { Err(ApiError::bad_request("routes is required")) } else { Ok(ids) }
    }
}

impl AlertFilter {
    /// Whether an alert is wanted at some time.
    pub fn period(&self) -> ApiResult<fn(&Alert, i64) -> bool> {
        Ok(match self.state.as_deref().unwrap_or("active") {
            "active" => |a, now| a.is_active(now),
            "upcoming" => |a, now| a.is_upcoming(now),
            "all" => |_, _| true,
            _ => return Err(ApiError::bad_request("state must be active, upcoming or all")),
        })
    }

    pub fn selection(&self, registry: &Registry) -> ApiResult<Selection> {
        let carriers = parse_ids(self.carriers.as_deref())?;
        Selection::new(registry, &carriers, &parse_ids(self.kinds.as_deref())?)
    }

    pub fn language(&self) -> &str {
        self.lang.as_deref().unwrap_or("fr")
    }

    /// Offset and limit.
    pub fn page(&self) -> ApiResult<(usize, usize)> {
        let offset = parse_cursor(self.cursor.as_deref())? as usize;
        Ok((offset, self.limit.unwrap_or(100).clamp(1, 500)))
    }
}
