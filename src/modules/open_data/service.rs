//! Live figures, and the list of the published files.

use std::collections::HashSet;
use std::path::PathBuf;

use super::dataset_path;
use super::response::{Dataset, LiveStats};
use crate::app::App;
use crate::core::http::{ApiError, ApiResult};
use crate::core::time::local_day;
use crate::modules::carriers::service::credits;
use crate::modules::statistics::model::{ON_TIME_SECONDS, is_early, is_on_time};

pub fn stats(app: &App) -> LiveStats {
    let state = app.state();
    let delays: Vec<i32> =
        state.vehicles.iter().filter(|v| !v.stale).filter_map(|v| v.delay).collect();
    let on_time = delays.iter().filter(|d| is_on_time(**d)).count();
    let early = delays.iter().filter(|d| is_early(**d)).count();
    let today = local_day(app.clock.now());
    let cancelled = state.trips.iter().filter(|((_, day), s)| s.cancelled && *day == today).count();
    let routes: HashSet<u32> = state.vehicles.iter().map(|v| v.route).collect();
    LiveStats {
        feed_time: state.feed_time,
        vehicles: state.vehicles.len(),
        measured: delays.len(),
        on_time,
        late: delays.len() - on_time - early,
        early,
        on_time_definition_seconds: ON_TIME_SECONDS,
        cancelled_trips: cancelled,
        active_routes: routes.len(),
    }
}

pub async fn datasets(app: &App) -> ApiResult<Vec<Dataset>> {
    let has_delays =
        |id: &str| app.carriers.get(id).is_some_and(|c| c.profile().capabilities.delays);
    let credits = credits(app).into_iter().filter(|(id, _)| has_delays(id));
    let credits: Vec<String> = credits.map(|(_, credit)| credit.text).collect();
    let attribution = format!("{} (données modifiées)", credits.join(" ; "));
    let dir = app.open_dir();
    Ok(tokio::task::spawn_blocking(move || super::datasets(&dir, &attribution)).await?)
}

/// Path and size of a published file.
pub async fn file(app: &App, id: String) -> ApiResult<(PathBuf, usize)> {
    let dir = app.open_dir();
    let work = move || {
        let path = dataset_path(&dir, &id)?;
        let size = path.metadata().ok()?.len() as usize;
        Some((path, size))
    };
    let found = tokio::task::spawn_blocking(work).await?;
    found.ok_or_else(|| ApiError::not_found("no such dataset"))
}
