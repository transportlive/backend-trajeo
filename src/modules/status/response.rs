//! State and settings of the service, and the credits of the open data.

use serde::Serialize;

use crate::modules::carriers::model::Attribution;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Readiness {
    pub timetable: String,
    pub timetable_valid: bool,
    pub feed_fresh: bool,
    pub feed_age_seconds: Option<i64>,
    pub vehicles: usize,
    pub sockets: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryView {
    pub retention_days: i64,
    pub step_seconds: i64,
    pub delay_minutes: i64,
}

#[derive(Serialize)]
pub struct MapView {
    pub bounds: [f64; 4],
}

#[derive(Serialize)]
pub struct ValidityView {
    pub version: String,
    pub from: String,
    pub to: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub server_time: i64,
    pub feed_mode: &'static str,
    pub photos_enabled: bool,
    pub traffic_enabled: bool,
    /// Can somebody get a link by e-mail?
    pub mail_enabled: bool,
    pub history: HistoryView,
    pub terms_version: String,
    pub photo_license_version: String,
    pub minimum_age: i32,
    pub map_style_url: Option<String>,
    pub web_push_key: Option<String>,
    pub attribution: Option<Attribution>,
    pub attributions: Vec<Credit>,
    pub map: MapView,
    pub timetable: ValidityView,
    pub refresh: Vec<RefreshView>,
}

/// Present pace of the measured positions of one carrier.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshView {
    pub carrier_id: &'static str,
    pub positions_seconds: Option<u32>,
}

/// Credit of one dataset.
#[derive(Serialize)]
pub struct Credit {
    pub id: String,
    #[serde(flatten)]
    pub attribution: Attribution,
}

/// Every open dataset behind the answers.
pub fn attributions(networks: &[(&str, Attribution)]) -> Vec<Credit> {
    let network = |(id, credit): &(&str, Attribution)| Credit {
        id: format!("network:{id}"),
        attribution: credit.clone(),
    };
    let addresses = Credit {
        id: "addresses".to_owned(),
        attribution: Attribution {
            text: "Adresses : BeSt Address, SPF BOSA et Service public de Wallonie (ICAR), \
                   CC BY 4.0, données modifiées"
                .to_owned(),
            url: "https://opendata.bosa.be/index.fr.html",
            license: "CC BY 4.0",
            dataset_date: None,
        },
    };
    let rails = Credit {
        id: "rails".to_owned(),
        attribution: Attribution {
            text: "Voies ferrées : Infrabel – Open Data, données simplifiées".to_owned(),
            url: "https://opendata.infrabel.be/explore/dataset/geosporen/",
            license: "CC0 1.0",
            dataset_date: None,
        },
    };
    networks.iter().map(network).chain([addresses, rails]).collect()
}
