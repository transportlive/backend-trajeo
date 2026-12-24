//! A commute to create or to change.

use serde::Deserialize;

use super::model::Commute;
use crate::core::http::extract::distinct;
use crate::core::http::extract::{clean_label, parse_clock};
use crate::core::http::{ApiError, ApiResult};
use crate::core::random::random_id;
use crate::timetable::Timetable;

/// A train category at a large station is a hundred routes. With ids of at most 25
/// characters, a full list takes a third of the largest body.
const MAX_COMMUTE_ROUTES: usize = 200;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommuteBody {
    name: Option<String>,
    from_stop_id: Option<String>,
    to_stop_id: Option<String>,
    route_ids: Option<Vec<String>>,
    days: Option<Vec<u8>>,
    between: Option<[String; 2]>,
}

impl CommuteBody {
    pub fn apply(self, old: Option<Commute>, t: &Timetable) -> ApiResult<Commute> {
        let missing =
            || ApiError::bad_request("name, fromStopId, toStopId, days and between are required");
        let mut commute = match old {
            Some(old) => old,
            None => Commute {
                id: random_id(),
                name: self.name.clone().ok_or_else(missing)?,
                from_stop: self.from_stop_id.clone().ok_or_else(missing)?,
                to_stop: self.to_stop_id.clone().ok_or_else(missing)?,
                routes: Vec::new(),
                days: self.days.as_ref().map(|_| 0).ok_or_else(missing)?,
                from_minute: self.between.as_ref().map(|_| 0).ok_or_else(missing)?,
                to_minute: 0,
            },
        };
        if let Some(name) = self.name {
            commute.name = clean_label(&name)?;
        }
        // Only what changes is compared with the timetable: a stop saved
        // earlier may have left it since.
        for (new, slot) in
            [(self.from_stop_id, &mut commute.from_stop), (self.to_stop_id, &mut commute.to_stop)]
        {
            if let Some(id) = new {
                t.find_stop(&id).ok_or_else(|| ApiError::bad_request("unknown stop"))?;
                *slot = id;
            }
        }
        if commute.from_stop == commute.to_stop {
            return Err(ApiError::bad_request("the two stops must be different"));
        }
        if let Some(ids) = self.route_ids {
            let ids = distinct(&ids);
            if ids.len() > MAX_COMMUTE_ROUTES || ids.iter().any(|id| t.find_route(id).is_none()) {
                return Err(ApiError::bad_request(format!(
                    "routeIds must be at most {MAX_COMMUTE_ROUTES} known routes"
                )));
            }
            commute.routes = ids;
        }
        if let Some(days) = self.days {
            if days.is_empty() || days.iter().any(|d| !(1..=7).contains(d)) {
                return Err(ApiError::bad_request("days go from 1 (Monday) to 7"));
            }
            commute.days = days.iter().fold(0, |bits, d| bits | 1 << (d - 1));
        }
        if let Some([from, to]) = self.between {
            commute.from_minute = parse_clock(Some(&from))?.unwrap_or(0);
            commute.to_minute = parse_clock(Some(&to))?.unwrap_or(0);
            if commute.from_minute >= commute.to_minute {
                return Err(ApiError::bad_request("between must be two times in order"));
            }
        }
        Ok(commute)
    }
}
