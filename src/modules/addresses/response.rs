//! Results of both kinds of search.

use serde::Serialize;

use super::model::{Hit, Kind};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub kind: &'static str,
    pub label: String,
    pub municipality: Option<String>,
    pub postal_code: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub stop_id: Option<String>,
}

impl From<Hit> for Place {
    fn from(hit: Hit) -> Self {
        Self {
            kind: match hit.kind {
                Kind::Address => "address",
                Kind::Street => "street",
                Kind::Place => "place",
            },
            label: hit.label,
            municipality: Some(hit.municipality),
            postal_code: Some(hit.postal_code),
            lat: hit.lat,
            lon: hit.lon,
            stop_id: None,
        }
    }
}
