//! Which detours, in which language.

use serde::Deserialize;

use crate::carriers::Registry;
use crate::carriers::selection::Selection;
use crate::core::geo::BBox;
use crate::core::http::extract::{parse_bbox, parse_ids};
use crate::core::http::{ApiError, ApiResult};

#[derive(Deserialize)]
pub struct DetourQuery {
    bbox: Option<String>,
    routes: Option<String>,
    stops: Option<String>,
    trips: Option<String>,
    carriers: Option<String>,
    kinds: Option<String>,
    source: Option<String>,
    lang: Option<String>,
}

#[derive(Deserialize)]
pub struct LanguageQuery {
    pub lang: Option<String>,
}

/// A checked question.
pub struct Filter {
    pub bbox: Option<BBox>,
    pub routes: Vec<String>,
    pub stops: Vec<String>,
    pub trips: Vec<String>,
    pub selection: Selection,
    pub has_observed: bool,
    pub has_announced: bool,
    pub language: &'static str,
}

/// One of the languages of the operators; French for all others.
pub fn language(asked: Option<&str>) -> &'static str {
    let known = ["fr", "nl", "de", "en"];
    known.into_iter().find(|l| Some(*l) == asked).unwrap_or("fr")
}

impl DetourQuery {
    pub fn check(&self, registry: &Registry) -> ApiResult<Filter> {
        let ids = |text: &Option<String>| parse_ids(text.as_deref());
        let (has_observed, has_announced) = match self.source.as_deref().unwrap_or("all") {
            "all" => (true, true),
            "observed" => (true, false),
            "announced" => (false, true),
            _ => return Err(ApiError::bad_request("source must be observed, announced or all")),
        };
        Ok(Filter {
            has_observed,
            has_announced,
            bbox: parse_bbox(self.bbox.as_deref())?,
            routes: ids(&self.routes)?,
            stops: ids(&self.stops)?,
            trips: ids(&self.trips)?,
            selection: Selection::new(registry, &ids(&self.carriers)?, &ids(&self.kinds)?)?,
            language: language(self.lang.as_deref()),
        })
    }
}
