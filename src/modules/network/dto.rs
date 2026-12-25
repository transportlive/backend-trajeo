//! Query strings.

use serde::Deserialize;

use crate::carriers::Registry;
use crate::carriers::selection::Selection;
use crate::core::geo::BBox;
use crate::core::http::extract::{parse_bbox, parse_ids};
use crate::core::http::{ApiError, ApiResult};
use crate::timetable::model::LANGUAGES;

#[derive(Deserialize)]
pub struct Language {
    lang: Option<String>,
}

impl Language {
    pub fn get(&self) -> &str {
        self.lang.as_deref().unwrap_or("fr")
    }

    /// One of those that have names, French otherwise.
    pub fn known(&self) -> &'static str {
        LANGUAGES.into_iter().find(|l| *l == self.get()).unwrap_or("fr")
    }
}

/// `carriers` and `kinds`, the same on every list.
#[derive(Deserialize)]
pub struct Choice {
    carriers: Option<String>,
    kinds: Option<String>,
}

impl Choice {
    pub fn check(&self, registry: &Registry) -> ApiResult<Selection> {
        let carriers = parse_ids(self.carriers.as_deref())?;
        Selection::new(registry, &carriers, &parse_ids(self.kinds.as_deref())?)
    }
}

#[derive(Deserialize)]
pub struct StopFilter {
    bbox: Option<String>,
    carriers: Option<String>,
    kinds: Option<String>,
}

/// Which stops of an area are wanted.
pub struct StopArea {
    pub bbox: BBox,
    pub platforms: bool,
    pub stations: bool,
    pub selection: Selection,
}

impl StopFilter {
    /// `kinds` holds types of stops, kinds of vehicles that serve them, or both.
    pub fn check(&self, registry: &Registry) -> ApiResult<StopArea> {
        let bbox = parse_bbox(self.bbox.as_deref())?
            .ok_or_else(|| ApiError::bad_request("bbox is required"))?;
        let (types, kinds): (Vec<String>, Vec<String>) = parse_ids(self.kinds.as_deref())?
            .into_iter()
            .partition(|k| ["stop", "station"].contains(&k.as_str()));
        let wants = |kind: &str| types.is_empty() || types.iter().any(|t| t == kind);
        let carriers = parse_ids(self.carriers.as_deref())?;
        Ok(StopArea {
            bbox,
            platforms: wants("stop"),
            stations: wants("station"),
            selection: Selection::new(registry, &carriers, &kinds)?,
        })
    }
}

#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    q: String,
    carriers: Option<String>,
    kinds: Option<String>,
}

impl SearchQuery {
    pub fn check(&self, registry: &Registry) -> ApiResult<(&str, Selection)> {
        if self.q.chars().count() > 100 {
            return Err(ApiError::bad_request("q is too long"));
        }
        let carriers = parse_ids(self.carriers.as_deref())?;
        let kinds = parse_ids(self.kinds.as_deref())?;
        Ok((&self.q, Selection::new(registry, &carriers, &kinds)?))
    }
}
