use std::sync::Arc;

use axum::Json as Body;
use axum::extract::State;
use serde::Deserialize;
use serde_json::{Value, json};

use super::error::{ApiError, ApiResult};
use super::extract::{Client, Json};
use crate::app::App;
use crate::plan::itinerary::{
    DEFAULT_WALK_METERS, MAX_WALK_METERS, Position, Request, plan as search,
};
use crate::ratelimit::Rule;
use crate::time::local_day;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanBody {
    from: Position,
    to: Position,
    time: Option<i64>,
    #[serde(default)]
    arrive_by: bool,
    max_walk_meters: Option<u32>,
}

pub async fn plan(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<PlanBody>,
) -> ApiResult<Body<Value>> {
    client.check(&app, Rule::Plan)?;
    if !body.from.is_valid() || !body.to.is_valid() {
        return Err(ApiError::bad_request("invalid coordinates"));
    }
    let time = body.time.unwrap_or_else(|| app.clock.now());
    let state = app.state();
    let t = &state.timetable;
    if !(t.base_day..=t.last_day + 1).contains(&local_day(time.clamp(0, 253_402_300_799))) {
        return Err(ApiError::bad_request("time is outside the timetable"));
    }
    let request = Request {
        from: body.from,
        to: body.to,
        time,
        arrive_by: body.arrive_by,
        max_walk_meters: body.max_walk_meters.unwrap_or(DEFAULT_WALK_METERS).min(MAX_WALK_METERS),
    };
    let shared = (app.clone(), state.clone());
    let work = move || {
        let (app, state) = shared;
        app.planners.with(&state.timetable, |scratch| search(&state, &request, scratch))
    };
    let itineraries = app.planners.slots.run(work).await?;
    Ok(Body(json!({
        "feedTime": state.feed_time,
        "walkingApproximate": true,
        "ranking": if body.arrive_by { "latestDeparture" } else { "earliestArrival" },
        "itineraries": itineraries,
    })))
}
