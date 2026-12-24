//! Widgets.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::modules::commutes::model::Commute;
use crate::modules::favorites::model::{Favorite, FavoriteKind};
use crate::modules::reports::model::Progress;
use crate::modules::zones::model::Zone;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WidgetType {
    RoutePunctuality,
    RouteByHour,
    StopReliability,
    Commute,
    ZoneActivity,
    CrowdingByHour,
    Disruptions,
    Contributions,
}

impl WidgetType {
    /// Name of its only parameter.
    pub fn param(self) -> Option<&'static str> {
        match self {
            Self::RoutePunctuality | Self::RouteByHour | Self::CrowdingByHour => Some("routeId"),
            Self::StopReliability => Some("stopId"),
            Self::Commute => Some("commuteId"),
            Self::ZoneActivity => Some("zoneId"),
            Self::Disruptions | Self::Contributions => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Widget {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: WidgetType,
    #[serde(default)]
    pub params: BTreeMap<String, String>,
}

impl Widget {
    pub fn param(&self) -> &str {
        self.params.values().next().map_or("", String::as_str)
    }
}

/// From the favourites, for who has not arranged anything yet.
fn default_widgets(favorites: &[Favorite]) -> Vec<Widget> {
    use WidgetType::*;
    let first = |kind| favorites.iter().find(|f| f.kind == kind).map(|f| f.id.clone());
    let (route, stop) = (first(FavoriteKind::Route), first(FavoriteKind::Stop));
    let list = [
        ("d1", RoutePunctuality, route.clone()),
        ("d2", RouteByHour, route),
        ("d3", StopReliability, stop),
        ("d4", Disruptions, None),
        ("d5", Contributions, None),
    ];
    list.into_iter()
        .filter(|(_, kind, target)| kind.param().is_some() == target.is_some())
        .map(|(id, kind, target)| Widget {
            id: id.to_owned(),
            kind,
            params: kind.param().map(str::to_owned).zip(target).into_iter().collect(),
        })
        .collect()
}

/// The saved list, or the default one.
pub fn widgets(saved: Option<&str>, favorites: &[Favorite]) -> Vec<Widget> {
    // A list that this version cannot read is replaced by the default one.
    let saved = saved.and_then(|text| serde_json::from_str(text).ok());
    saved.unwrap_or_else(|| default_widgets(favorites))
}

/// What belongs to the user, read at once.
pub struct Owned {
    pub widgets: Vec<Widget>,
    /// Followed lines.
    pub routes: Vec<String>,
    pub zones: Vec<Zone>,
    pub commutes: Vec<Commute>,
    pub progress: Progress,
    /// Reports that are not settled yet.
    pub pending: i64,
}
