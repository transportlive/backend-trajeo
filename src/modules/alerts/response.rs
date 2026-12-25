//! An alert in one language.

use serde::Serialize;

use crate::carriers::model::Alert;

#[derive(Serialize)]
pub struct Period {
    pub start: Option<i64>,
    pub end: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertView {
    pub id: String,
    pub carrier_id: &'static str,
    pub header: String,
    pub description: String,
    /// The one of the texts, which may not be the one that was asked for.
    pub language: Option<String>,
    pub url: Option<String>,
    pub cause: u32,
    pub effect: u32,
    pub active: bool,
    pub periods: Vec<Period>,
    pub route_ids: Vec<String>,
    pub stop_ids: Vec<String>,
    pub trip_ids: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertList {
    pub feed_time: i64,
    pub items: Vec<AlertView>,
    pub next_cursor: Option<String>,
}

/// What a rider should know about a line before trusting it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Disruption {
    pub route_id: String,
    /// Alerts in force.
    pub alerts: u32,
    /// Trips of today that will not run, or did not.
    pub cancelled: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisruptionList {
    pub feed_time: i64,
    pub items: Vec<Disruption>,
}

/// The app opens this link: nothing but https goes through, and no name before
/// the address, which would pass for it.
fn is_plain_link(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let address = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Programs disagree on what a backslash is.
    let is_odd = url.contains(|c: char| c == '\\' || c.is_whitespace());
    !address.is_empty() && !address.contains('@') && !is_odd
}

pub fn alert_view(alert: &Alert, language: &str, now: i64) -> AlertView {
    let url = Some(alert.url.get(language)).filter(|u| is_plain_link(u));
    AlertView {
        id: alert.id.clone(),
        carrier_id: alert.carrier,
        header: alert.header.get(language).to_owned(),
        description: alert.description.get(language).to_owned(),
        language: alert.header.language(language),
        url: url.map(str::to_owned),
        cause: alert.cause,
        effect: alert.effect,
        active: alert.is_active(now),
        periods: alert.periods.iter().map(|&(start, end)| Period { start, end }).collect(),
        route_ids: alert.routes.clone(),
        stop_ids: alert.stops.clone(),
        trip_ids: alert.trips.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_shows_where_it_leads() {
        for good in ["https://www.letec.be/a?b=c@d", "https://stib.be"] {
            assert!(is_plain_link(good), "{good}");
        }
        for bad in [
            "http://letec.be",
            "https://",
            "https:///x",
            "https://letec.be:x@evil.example/",
            "https://letec.be\\@evil.example",
            "https://a b",
            "javascript:x",
        ] {
            assert!(!is_plain_link(bad), "{bad}");
        }
    }
}
