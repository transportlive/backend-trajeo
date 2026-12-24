//! Prices in force.

use super::model::Tickets;
use crate::app::App;
use crate::core::http::{ApiError, ApiResult};
use crate::core::time::{format_day, local_day};

pub fn options(app: &App, carrier: &str) -> ApiResult<Tickets> {
    let tickets = app.tickets.get(carrier).ok_or_else(|| ApiError::not_found("unknown carrier"))?;
    let mut tickets = tickets.on(local_day(app.clock.now()));
    if tickets.source_date.is_empty() {
        // The link comes from the operator's dataset, and is as old as it.
        let state = app.state();
        let day = state.timetable.part(carrier).map(|part| part.dataset_day);
        tickets.source_date = day.map(format_day).unwrap_or_default();
    }
    Ok(tickets)
}
