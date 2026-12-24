//! Runs the searches, a few at a time.

use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::dto::PlanBody;
use super::itinerary;
use super::response;
use super::scratch::Scratch;
use crate::app::App;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::Rule;
use crate::core::limits::slots::Slots;
use crate::core::time::local_day;
use crate::timetable::Timetable;

/// Search buffers (about 17 MB each for four carriers), one per simultaneous search.
pub struct Planners {
    slots: Slots,
    pool: Mutex<Vec<Scratch>>,
}

impl Planners {
    pub fn new(count: usize) -> Self {
        Self { slots: Slots::new(count), pool: Mutex::new(Vec::new()) }
    }

    fn with<T>(&self, timetable: &Timetable, run: impl FnOnce(&mut Scratch) -> T) -> T {
        let (stops, patterns) = (timetable.stops.len(), timetable.patterns.len());
        let taken = self.pool.lock().unwrap_or_else(|e| e.into_inner()).pop();
        let mut scratch = taken
            .filter(|s| s.fits(stops, patterns))
            .unwrap_or_else(|| Scratch::new(stops, patterns));
        let result = run(&mut scratch);
        self.pool.lock().unwrap_or_else(|e| e.into_inner()).push(scratch);
        result
    }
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
    let work = move || {
        let search = |scratch: &mut Scratch| itinerary::plan(&state, &request, scratch);
        shared.planners.with(&state.timetable, search)
    };
    let itineraries = app.planners.slots.run(work).await?;
    Ok(response::plan(feed_time, arrive_by, &itineraries))
}
