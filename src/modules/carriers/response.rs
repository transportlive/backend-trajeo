//! A carrier and its state as the app receives them.

use serde::Serialize;

use crate::carriers::model::Profile;

#[derive(Serialize)]
pub struct CapabilitiesView {
    pub positions: &'static str,
    pub delays: bool,
    pub alerts: bool,
    pub crowding: bool,
    pub body: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attribution {
    pub text: String,
    pub url: &'static str,
    pub license: &'static str,
    pub dataset_date: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CarrierView {
    pub id: &'static str,
    pub name: &'static str,
    pub short_name: &'static str,
    pub color: &'static str,
    pub text_color: &'static str,
    pub region: &'static str,
    pub kinds: &'static [&'static str],
    pub website: &'static str,
    pub languages: &'static [&'static str],
    pub capabilities: CapabilitiesView,
    pub attribution: Attribution,
    /// Its timetable is loaded.
    pub available: bool,
}

#[derive(Serialize)]
pub struct ValidityView {
    pub version: String,
    pub from: String,
    pub to: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedView {
    pub kind: &'static str,
    pub feed_time: Option<i64>,
    pub fresh: bool,
}

#[derive(Serialize)]
pub struct CarrierStatus {
    pub id: &'static str,
    pub available: bool,
    pub timetable: Option<ValidityView>,
    pub feeds: Vec<FeedView>,
    pub vehicles: usize,
}

/// The licence asks for the date of the dataset next to the name.
pub fn attribution(profile: &Profile, dataset_date: Option<String>) -> Attribution {
    let text = match &dataset_date {
        Some(date) => format!("{} – {date}", profile.credit),
        None => profile.credit.to_owned(),
    };
    Attribution { text, url: profile.data_url, license: profile.license, dataset_date }
}

pub fn carrier_view(profile: &'static Profile, dataset_date: Option<String>) -> CarrierView {
    let abilities = &profile.capabilities;
    CarrierView {
        id: profile.id,
        name: profile.name,
        short_name: profile.short_name,
        color: profile.color,
        text_color: profile.text_color,
        region: profile.region,
        kinds: profile.kinds,
        website: profile.website,
        languages: profile.languages,
        capabilities: CapabilitiesView {
            positions: if abilities.measured_positions { "measured" } else { "estimated" },
            delays: abilities.delays,
            alerts: abilities.alerts,
            crowding: abilities.crowding,
            body: abilities.body,
        },
        available: dataset_date.is_some(),
        attribution: attribution(profile, dataset_date),
    }
}
