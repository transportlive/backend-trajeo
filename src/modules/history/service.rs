//! What part of the past can be shown.

use super::dto::Params;
use super::recorder::RangeQuery;
use crate::app::App;
use crate::core::config::Film;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult};
use crate::core::limits::rate::Rule;

/// Bounds that respect the retention period even before the next purge, and the
/// delay that keeps the history apart from the live map.
pub fn available(app: &App) -> Option<(i64, i64)> {
    let now = app.clock.now();
    let (from, to) = app.history.range()?;
    let range = (
        from.max(now - app.config.history_days * 86_400),
        to.min(now - app.config.history_delay_minutes * 60),
    );
    (range.0 <= range.1).then_some(range)
}

/// What to read for a film of the map.
pub fn film(app: &App, client: &Client, params: &Params) -> ApiResult<RangeQuery> {
    if app.config.history_film == Film::None {
        return Err(ApiError::not_found("the replay of the map is turned off"));
    }
    client.check(app, Rule::History)?;
    let mut query = params.check(&app.carriers)?;
    let (oldest, newest) =
        available(app).ok_or_else(|| ApiError::not_found("nothing recorded yet"))?;
    // May leave nothing: the answer is then empty.
    query.from = query.from.max(oldest);
    query.to = query.to.min(newest);
    Ok(query)
}
