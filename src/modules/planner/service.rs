//! Runs the searches, a few at a time.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::dto::PlanBody;
use super::itinerary;
use super::model::Way;
use super::response;
use super::scratch::Scratch;
use crate::app::App;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::limits::rate::Rule;
use crate::core::limits::slots::Slots;
use crate::core::sync::lock;
use crate::core::time::Day;
use crate::core::time::local_day;
use crate::modules::vehicles::model::LiveState;
use crate::timetable::Timetable;

/// Search buffers (about 17 MB each for four carriers), one per simultaneous search.
pub struct Planners {
    slots: Slots,
    pool: Mutex<Pool>,
}

/// Seventeen megabytes for each buffer, for the whole network.
#[derive(Default)]
struct Pool {
    free: Vec<Scratch>,
    is_used: bool,
}

impl Planners {
    pub fn new(count: usize) -> Self {
        Self { slots: Slots::new(count), pool: Mutex::default() }
    }

    fn with<T>(&self, timetable: &Timetable, run: impl FnOnce(&mut Scratch) -> T) -> T {
        let (stops, patterns) = (timetable.stops.len(), timetable.patterns.len());
        let taken = lock(&self.pool).free.pop();
        let mut scratch = taken
            .filter(|s| s.fits(stops, patterns))
            .unwrap_or_else(|| Scratch::new(stops, patterns));
        let result = run(&mut scratch);
        let mut pool = lock(&self.pool);
        pool.free.push(scratch);
        pool.is_used = true;
        result
    }

    /// Gives the buffers back when nobody searched since the last call.
    pub fn rest(&self) {
        let mut pool = lock(&self.pool);
        if !std::mem::take(&mut pool.is_used) {
            pool.free = Vec::new();
        }
    }
}

/// The first way from a stop to another at or after `time`. Blocking, some tens of
/// milliseconds: the caller limits how many run.
pub fn first_way(app: &App, state: &LiveState, ends: (u32, u32), time: i64) -> Option<Way> {
    app.planners.with(&state.timetable, |s| itinerary::first_way(state, ends, time, s))
}

/// A journey made of one trip, between two of its stops.
pub fn ride_alone(state: &LiveState, trip: (u32, Day), stops: (u32, u32)) -> Way {
    itinerary::ride_alone(state, trip, stops)
}

/// The first way for a request, among the searches of the others.
pub async fn ask_first_way(app: &Arc<App>, ends: (u32, u32), time: i64) -> ApiResult<Option<Way>> {
    let (shared, state) = (app.clone(), app.state());
    let work = move |_: &AtomicBool| first_way(&shared, &state, ends, time);
    app.planners.slots.try_run(PATIENCE, work).await?.ok_or_else(ApiError::busy)
}

pub async fn plan(app: &Arc<App>, client: &Client, body: PlanBody) -> ApiResult<Value> {
    client.check(app, Rule::Plan)?;
    let request = body.check(app.clock.now(), &app.carriers)?;
    let state = app.state();
    let t = &state.timetable;
    let day = local_day(request.time.clamp(0, 253_402_300_799));
    if !(t.base_day..=t.last_day + 1).contains(&day) {
        return Err(ApiError::bad_request("time is outside the timetable"));
    }
    let (feed_time, arrive_by) = (state.feed_time, request.arrive_by);
    let shared = app.clone();
    let work = move |_: &AtomicBool| {
        let search = |scratch: &mut Scratch| itinerary::plan(&state, &request, scratch);
        shared.planners.with(&state.timetable, search)
    };
    let itineraries = app.planners.slots.try_run(PATIENCE, work).await?;
    let itineraries = itineraries.ok_or_else(ApiError::busy)?;
    Ok(response::plan(feed_time, arrive_by, &itineraries))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::line_timetable;

    #[test]
    fn buffers_are_kept_while_people_search_and_given_back_after() {
        let (t, planners) = (line_timetable(), Planners::new(2));
        let free = || lock(&planners.pool).free.len();
        planners.with(&t, |_| assert_eq!(free(), 0));
        planners.rest();
        assert_eq!(free(), 1, "used since the last call");
        planners.with(&t, |_| assert_eq!(free(), 0, "the same one again"));
        planners.rest();
        planners.rest();
        assert_eq!(free(), 0);
        planners.with(&t, |_| {});
        assert_eq!(free(), 1);
    }
}
