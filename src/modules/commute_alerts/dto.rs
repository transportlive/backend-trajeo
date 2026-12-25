//! The settings of a switch.

use serde::Deserialize;

use super::model::{Language, Settings};
use crate::core::http::extract::parse_clock;
use crate::core::http::{ApiError, ApiResult};
use crate::modules::commutes::model::Commute;

const DEFAULT_MINUTES: u16 = 30;
const MINUTES: std::ops::RangeInclusive<u16> = 10..=120;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleBody {
    minutes_before: Option<u16>,
    departure: Option<String>,
    quiet: Option<[String; 2]>,
    show_places: Option<bool>,
    language: Option<String>,
}

impl RuleBody {
    pub fn check(&self, commute: &Commute) -> ApiResult<Settings> {
        let minutes_before = self.minutes_before.unwrap_or(DEFAULT_MINUTES);
        if !MINUTES.contains(&minutes_before) {
            return Err(ApiError::bad_request("minutesBefore goes from 10 to 120"));
        }
        let departure = parse_clock(self.departure.as_deref())?;
        if departure.is_some_and(|m| !(commute.from_minute..commute.to_minute).contains(&m)) {
            return Err(ApiError::bad_request("departure must be inside the commute"));
        }
        let quiet = match &self.quiet {
            Some([from, to]) => parse_clock(Some(from))?.zip(parse_clock(Some(to))?),
            None => None,
        };
        if quiet.is_some_and(|(from, to)| from == to) {
            return Err(ApiError::bad_request("quiet must be two different times"));
        }
        let name = self.language.as_deref().unwrap_or("fr");
        let language = Language::parse(name)
            .ok_or_else(|| ApiError::bad_request("language is fr, nl or en"))?;
        let show_places = self.show_places.unwrap_or(false);
        Ok(Settings { minutes_before, departure, quiet, show_places, language })
    }
}
