use std::sync::Arc;

use axum::Json as Body;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use super::error::{ApiError, ApiResult};
use super::extract::{Client, DeviceId, Json, MaybeAuth};
use super::views::vehicle_kind;
use crate::app::App;
use crate::bodies;
use crate::clock::real_now;
use crate::crowding::{LEVELS, is_near};
use crate::geo::distance;
use crate::live::engine::{LiveState, LiveVehicle};
use crate::ratelimit::Rule;
use crate::store::{Report, User};
use crate::time::Day;
use crate::votes::{STRANGER, Vote};

/// Weight of a report without location. A position proves little: that of the
/// bus is public.
const UNCHECKED: f32 = 0.4;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrowdingBody {
    vehicle_handle: u32,
    level: u8,
    lat: Option<f64>,
    lon: Option<f64>,
}

/// Limits the reports, then describes who speaks about this trip. For any kind
/// of report about a vehicle.
fn voice(
    app: &App,
    client: &Client,
    user: Option<&User>,
    device: &DeviceId,
    trip: &(String, Day),
    checked: bool,
    answer: usize,
) -> ApiResult<Vote> {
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
    let established = user.is_some_and(|u| u.is_established(real_now()));
    let trust = user.map_or(1.0, |u| u.trust as f32);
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
        ApiError::new(
            StatusCode::NOT_FOUND,
            "no_vehicle",
            "this vehicle is not on the road any more",
        )
    })?;
    match position {
        (Some(lat), Some(lon)) => {
            // Compared here and nowhere else: the position is neither stored nor logged.
            let meters = distance(lat, lon, vehicle.lat(), vehicle.lon());
            if is_near(meters, app.clock.now() - vehicle.time, vehicle.speed_kmh) {
                Ok((vehicle, true))
            } else {
                Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "too_far",
                    "reports are for people on board or at the stop",
                ))
            }
        }
        (None, None) => Ok((vehicle, false)),
        _ => Err(ApiError::bad_request("lat and lon go together")),
    }
}

pub async fn crowding(
    State(app): State<Arc<App>>,
    client: Client,
    MaybeAuth(user): MaybeAuth,
    device: DeviceId,
    Json(body): Json<CrowdingBody>,
) -> ApiResult<Body<Value>> {
    if !LEVELS.contains(&body.level) {
        return Err(ApiError::bad_request("level must be 1, 2 or 3"));
    }
    let state = app.state();
    let (vehicle, checked) = subject(&app, &state, body.vehicle_handle, (body.lat, body.lon))?;
    let trip = (vehicle.trip_id.clone(), vehicle.day);
    let answer = usize::from(body.level);
    let vote = voice(&app, &client, user.as_ref(), &device, &trip, checked, answer)?;
    let (summary, is_new) = app.board.vote(trip, vote);
    let route = state.timetable.routes.get(vehicle.route as usize);
    if let Some(route) = route.filter(|_| is_new && !app.config.is_demo()) {
        app.stats.crowding(app.clock.now(), state.timetable.text(route.id), body.level);
    }
    // Only a located report by a member of the game can earn points.
    if let Some(user) = user.filter(|u| u.gamification && checked) {
        let report = Report {
            user_id: user.id,
            trip_id: vehicle.trip_id.clone(),
            day: vehicle.day,
            level: body.level,
            at: app.clock.now(),
        };
        app.store(move |s| s.put_report(&report)).await?;
    }
    Ok(Body(json!({
        "vehicleHandle": body.vehicle_handle,
        "crowding": summary,
        "positionChecked": checked,
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodyReport {
    vehicle_handle: u32,
    body: String,
    lat: Option<f64>,
    lon: Option<f64>,
}

/// Same rules as crowding, and the same allowance of reports. Earns no points:
/// the first rider settles it for the whole trip.
pub async fn body(
    State(app): State<Arc<App>>,
    client: Client,
    MaybeAuth(user): MaybeAuth,
    device: DeviceId,
    Json(report): Json<BodyReport>,
) -> ApiResult<Body<Value>> {
    let answer = bodies::parse(&report.body)
        .ok_or_else(|| ApiError::bad_request("body must be standard, articulated or midi"))?;
    let state = app.state();
    let position = (report.lat, report.lon);
    let (vehicle, checked) = subject(&app, &state, report.vehicle_handle, position)?;
    let route = state.timetable.routes.get(vehicle.route as usize);
    if route.is_some_and(|r| vehicle_kind(r.kind) != "bus") {
        return Err(ApiError::bad_request("only the body of a bus can be reported"));
    }
    let trip = (vehicle.trip_id.clone(), vehicle.day);
    let vote = voice(&app, &client, user.as_ref(), &device, &trip, checked, answer.into())?;
    Ok(Body(json!({
        "vehicleHandle": report.vehicle_handle,
        "body": app.board.vote_body(trip, vote).view(),
        "positionChecked": checked,
    })))
}
