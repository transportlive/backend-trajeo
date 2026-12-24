//! Who may report what about a vehicle, and how much it counts.

use std::collections::HashSet;

use serde_json::Value;

use super::bodies;
use super::crowding::{LEVELS, is_near, is_near_estimate};
use super::dto::{BodyReport, CrowdingBody};
use super::model::Report;
use super::response;
use super::votes::{STRANGER, Vote};
use crate::app::App;
use crate::carriers::model::Capabilities;
use crate::core::clock::real_now;
use crate::core::geo::distance;
use crate::core::http::extract::{Client, DeviceId};
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::Rule;
use crate::core::time::Day;
use crate::modules::accounts::model::User;
use crate::modules::network::model::vehicle_kind;
use crate::modules::photos::model::{Photo, PhotoStatus};
use crate::modules::photos::service::all_of;
use crate::modules::vehicles::model::{LiveState, LiveVehicle};

/// Weight of a report without location. A position proves little: that of the
/// bus is public.
const UNCHECKED: f32 = 0.4;

/// Someone who reports.
pub struct Reporter {
    pub client: Client,
    pub user: Option<User>,
    pub device: DeviceId,
}

/// Limits the reports, then describes who speaks about this trip. For any kind
/// of report about a vehicle.
fn voice(
    app: &App,
    who: &Reporter,
    trip: &(String, Day),
    checked: bool,
    answer: usize,
) -> ApiResult<Vote> {
    let Reporter { client, user, device } = who;
    let who = match (user, &device.0) {
        (Some(user), _) => format!("user:{}", user.id),
        (None, Some(id)) => format!("device:{id}"),
        (None, None) => {
            return Err(ApiError::bad_request("an account or an X-Device-Id header is required"));
        }
    };
    app.limiter.check(Rule::Report, &who).map_err(ApiError::rate_limited)?;
    // Many riders can share an address: this one is wide.
    client.check(app, Rule::ReportNetwork)?;
    let established = user.as_ref().is_some_and(|u| u.is_established(real_now()));
    let trust = user.as_ref().map_or(1.0, |u| u.trust as f32);
    Ok(Vote {
        voter: app.tokens.voter(&who, &trip.0, trip.1),
        network: app.tokens.voter(&format!("network:{}", client.site), &trip.0, trip.1),
        established,
        checked,
        answer,
        at: app.clock.now(),
        weight: trust
            * if established { 1.0 } else { STRANGER }
            * if checked { 1.0 } else { UNCHECKED },
    })
}

/// The vehicle of a report, and whether the rider is known to be near it.
fn subject<'a>(
    app: &App,
    state: &'a LiveState,
    handle: u32,
    position: (Option<f64>, Option<f64>),
) -> ApiResult<(&'a LiveVehicle, bool)> {
    let vehicle = state.vehicle(handle).filter(|v| !v.stale).ok_or_else(|| {
        ApiError::missing("no_vehicle", "this vehicle is not on the road any more")
    })?;
    match position {
        (Some(lat), Some(lon)) => {
            // Compared here and nowhere else: the position is neither stored nor logged.
            let meters = distance(lat, lon, vehicle.lat(), vehicle.lon());
            let near = if vehicle.is_estimated() {
                is_near_estimate(meters)
            } else {
                is_near(meters, app.clock.now() - vehicle.time, vehicle.speed_kmh)
            };
            if near {
                Ok((vehicle, true))
            } else {
                Err(ApiError::denied("too_far", "reports are for people on board or at the stop"))
            }
        }
        (None, None) => Ok((vehicle, false)),
        _ => Err(ApiError::bad_request("lat and lon go together")),
    }
}

/// Is this kind of report useful for the carrier of a vehicle?
fn accepts(app: &App, vehicle: &LiveVehicle, wanted: fn(&Capabilities) -> bool) -> ApiResult<()> {
    let carrier = app.carriers.get(vehicle.carrier).map(|c| &c.profile().capabilities);
    carrier.is_some_and(wanted).then_some(()).ok_or_else(no_vehicle)
}

fn no_vehicle() -> ApiError {
    ApiError::conflict("no_vehicle", "this vehicle cannot be observed")
}

pub async fn crowding(app: &App, who: Reporter, body: CrowdingBody) -> ApiResult<Value> {
    if !LEVELS.contains(&body.level) {
        return Err(ApiError::bad_request("level must be 1, 2 or 3"));
    }
    let state = app.state();
    let (vehicle, checked) = subject(app, &state, body.vehicle_handle, (body.lat, body.lon))?;
    accepts(app, vehicle, |c| c.crowding)?;
    let trip = (vehicle.trip_id.clone(), vehicle.day);
    let vote = voice(app, &who, &trip, checked, usize::from(body.level))?;
    let (summary, is_new) = app.board.vote(trip, vote);
    let route = state.timetable.routes.get(vehicle.route as usize);
    if let Some(route) = route.filter(|_| is_new && !app.config.is_demo()) {
        app.stats.crowding(app.clock.now(), state.timetable.text(route.id), body.level);
    }
    // Only a located report by a member of the game can earn points.
    if let Some(user) = who.user.filter(|u| u.gamification && checked) {
        let report = Report {
            user_id: user.id,
            trip_id: vehicle.trip_id.clone(),
            day: vehicle.day,
            level: body.level,
            at: app.clock.now(),
        };
        app.store(move |s| s.put_report(&report)).await?;
    }
    Ok(response::crowding(body.vehicle_handle, summary, checked))
}

/// Same rules as crowding, and the same allowance of reports. Earns no points:
/// the first rider settles it for the whole trip.
pub fn body(app: &App, who: &Reporter, report: &BodyReport) -> ApiResult<Value> {
    let answer = bodies::parse(&report.body)
        .ok_or_else(|| ApiError::bad_request("body must be standard, articulated or midi"))?;
    let state = app.state();
    let position = (report.lat, report.lon);
    let (vehicle, checked) = subject(app, &state, report.vehicle_handle, position)?;
    accepts(app, vehicle, |c| c.body)?;
    if vehicle.is_estimated() {
        return Err(no_vehicle());
    }
    let route = state.timetable.routes.get(vehicle.route as usize);
    if route.is_some_and(|r| vehicle_kind(r.kind) != "bus") {
        return Err(ApiError::bad_request("only the body of a bus can be reported"));
    }
    let trip = (vehicle.trip_id.clone(), vehicle.day);
    let vote = voice(app, who, &trip, checked, answer.into())?;
    let summary = app.board.vote_body(trip, vote);
    Ok(response::body(report.vehicle_handle, summary, checked))
}

pub async fn progress(app: &App, user_id: String) -> ApiResult<Value> {
    let (counters, photos) =
        app.store(move |s| Ok((s.progress(&user_id)?, all_of(s, &user_id)?))).await?;
    let approved: Vec<&Photo> =
        photos.iter().filter(|p| p.status == PhotoStatus::Approved).collect();
    let models: HashSet<_> = approved.iter().filter_map(|p| p.vehicle_model.as_deref()).collect();
    Ok(response::progress(&counters, approved.len(), models.len()))
}
