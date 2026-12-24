//! What is measured at the stops, and the figures made from it.

use std::collections::BTreeMap;

use serde::Serialize;

/// "On time": less than three minutes late, and not more than one early.
pub const ON_TIME_SECONDS: i32 = 180;

const EARLY_SECONDS: i32 = -60;

pub fn is_on_time(delay: i32) -> bool {
    delay > EARLY_SECONDS && delay < ON_TIME_SECONDS
}

pub fn is_early(delay: i32) -> bool {
    delay <= EARLY_SECONDS
}

/// One scheduled time at one stop.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    pub stop: String,
    pub route: String,
    /// Scheduled time, minutes since midnight on the clock.
    pub minute: u16,
    /// Seconds. `None` = cancelled.
    pub delay: Option<i32>,
    /// The one that counts for the route: each trip has one, half way.
    pub main: bool,
}

/// Rider reports on a route: seats, standing, full.
pub type Crowding = [u32; 3];

/// A quarter of an hour, as it is being measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quarter {
    /// Recorded steps of 30 seconds, one bit for each.
    pub steps: u32,
    pub measures: Vec<Measure>,
    pub crowding: BTreeMap<String, Crowding>,
}

/// Which part of a period was really recorded.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub from: i64,
    pub to: i64,
    /// 0 to 1.
    pub observed_share: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HourCount {
    pub hour: u8,
    pub count: Option<u64>,
    pub median_delay: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayCount {
    pub date: String,
    pub passages: Option<u64>,
    pub median_delay: Option<i32>,
    pub observed_share: f64,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteDelay {
    pub route_id: String,
    pub passages: u64,
    pub median_delay: Option<i32>,
    pub p90_delay: Option<i32>,
    pub on_time_share: Option<f64>,
}

#[derive(Debug, PartialEq)]
pub struct ZoneReport {
    pub coverage: Coverage,
    pub passages: Option<u64>,
    pub median_delay: Option<i32>,
    pub hours: Vec<HourCount>,
    pub routes: Vec<RouteDelay>,
    pub days: Vec<DayCount>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayPunctuality {
    pub date: String,
    pub passages: u64,
    pub on_time_share: Option<f64>,
    pub network_on_time_share: Option<f64>,
    pub observed_share: f64,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HourDelay {
    pub hour: u8,
    pub passages: u64,
    pub median_delay: Option<i32>,
    pub p90_delay: Option<i32>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct HourCrowding {
    pub hour: u8,
    pub reports: u32,
    pub seats: u32,
    pub standing: u32,
    pub full: u32,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum Answer {
    RoutePunctuality {
        on_time_share: Option<f64>,
        network_on_time_share: Option<f64>,
        days: Vec<DayPunctuality>,
    },
    RouteByHour {
        hours: Vec<HourDelay>,
    },
    StopReliability {
        median_delay: Option<i32>,
        p90_delay: Option<i32>,
        on_time_share: Option<f64>,
        routes: Vec<RouteDelay>,
    },
    CrowdingByHour {
        hours: Vec<HourCrowding>,
    },
    /// In the order of the question.
    #[serde(skip)]
    Cancellations(Vec<u32>),
}

#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommuteReport {
    /// Median, in seconds, of all the departures of the period.
    pub usual_delay: Option<i32>,
    pub cancelled_share: Option<f64>,
    #[serde(rename = "departureFor90")]
    pub departure_for_90: Option<String>,
    pub arrive_by: String,
    pub departure_route_id: Option<String>,
    /// Days behind the advice, and share of them that arrived on time.
    pub departure_sample: Option<u32>,
    pub departure_on_time_share: Option<f64>,
    /// Day whose timetable was read.
    pub departure_date: Option<String>,
}
