//! The switches and the alerts as their owner sees them.

use serde::Serialize;

use super::model::{AlertRule, Coming, News, NewsState, Reason, RuleState, Watch};
use crate::core::http::extract::clock_text;
use crate::modules::planner::model::{Way, WayRide, WayStop};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComingView {
    departure: i64,
    arrival: i64,
    kind: &'static str,
    carrier_id: String,
    route_id: String,
    line: String,
    headsign: String,
}

/// What the person chose.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    commute_id: String,
    minutes_before: u16,
    departure: Option<String>,
    quiet: Option<[Option<String>; 2]>,
    show_places: bool,
    language: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    #[serde(flatten)]
    settings: SettingsView,
    watch: &'static str,
    next: Option<ComingView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StopView {
    stop_id: String,
    name: String,
    platform: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RideView {
    kind: String,
    carrier_id: String,
    route_id: String,
    trip_id: String,
    line: String,
    headsign: String,
    departure: i64,
    arrival: i64,
    from: StopView,
    to: StopView,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WayView {
    departure: i64,
    arrival: i64,
    transfers: usize,
    walk_meters: u32,
    unconfirmed: Vec<String>,
    rides: Vec<RideView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertView {
    id: String,
    commute_id: String,
    state: &'static str,
    reason: Reason,
    departure: i64,
    arrival: i64,
    kind: String,
    carrier_id: String,
    route_id: String,
    line: String,
    headsign: String,
    from: String,
    to: String,
    /// The operator says something now: what is shown is up to date.
    fresh: bool,
    next_state: &'static str,
    next: Option<WayView>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Serialize)]
pub struct Overview {
    pub demo: bool,
    pub rules: Vec<RuleView>,
    pub items: Vec<AlertView>,
}

impl From<&AlertRule> for SettingsView {
    fn from(rule: &AlertRule) -> Self {
        let settings = &rule.settings;
        Self {
            commute_id: rule.commute.id.clone(),
            minutes_before: settings.minutes_before,
            departure: clock_text(Some(rule.departure())),
            quiet: settings.quiet.map(|(from, to)| [from, to].map(|m| clock_text(Some(m)))),
            show_places: settings.show_places,
            language: settings.language.code(),
        }
    }
}

impl From<Coming> for ComingView {
    fn from(coming: Coming) -> Self {
        Self {
            departure: coming.leaves,
            arrival: coming.arrives,
            kind: coming.kind,
            carrier_id: coming.carrier,
            route_id: coming.route_id,
            line: coming.line,
            headsign: coming.headsign,
        }
    }
}

impl From<RuleState> for RuleView {
    fn from(state: RuleState) -> Self {
        Self {
            settings: SettingsView::from(&state.rule),
            watch: match state.watch {
                Watch::On => "on",
                Watch::Silent => "silent",
                Watch::NotPublished => "notPublished",
                Watch::NoDirect => "noDirect",
            },
            next: state.next.map(ComingView::from),
        }
    }
}

fn stop(stop: WayStop) -> StopView {
    StopView { stop_id: stop.id, name: stop.name, platform: stop.platform }
}

fn ride(ride: WayRide) -> RideView {
    RideView {
        kind: ride.kind,
        carrier_id: ride.carrier,
        route_id: ride.route_id,
        trip_id: ride.trip_id,
        line: ride.line,
        headsign: ride.headsign,
        departure: ride.departure,
        arrival: ride.arrival,
        from: stop(ride.from),
        to: stop(ride.to),
    }
}

fn way(way: Way, unconfirmed: Vec<String>) -> WayView {
    WayView {
        departure: way.departure,
        arrival: way.arrival,
        transfers: way.rides.len().saturating_sub(1),
        walk_meters: way.walk_meters,
        unconfirmed,
        rides: way.rides.into_iter().map(ride).collect(),
    }
}

impl From<NewsState> for AlertView {
    fn from(state: NewsState) -> Self {
        let NewsState { news, is_fresh, unconfirmed } = state;
        let News { story, .. } = news;
        Self {
            id: news.id,
            commute_id: news.commute_id,
            state: if story.is_restored { "restored" } else { "cancelled" },
            reason: story.reason,
            departure: news.leaves,
            arrival: news.arrives,
            kind: story.kind,
            carrier_id: story.carrier,
            route_id: story.route_id,
            line: story.line,
            headsign: story.headsign,
            from: story.from,
            to: story.to,
            fresh: is_fresh,
            next_state: match story.next {
                Some(_) => "found",
                None if story.is_searched => "none",
                None => "pending",
            },
            next: story.next.map(|next| way(next, unconfirmed)),
            created_at: news.created_at,
            updated_at: news.updated_at,
        }
    }
}
