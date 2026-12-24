//! Figures of a circle, read once for everyone, and the saved zones.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::Serialize;

use super::dto::{ZoneBody, ZoneRequest};
use super::model::Zone;
use super::response::ZoneView;
use crate::app::App;
use crate::carriers::selection::Selection;
use crate::core::clock::real_now;
use crate::core::config::Film;
use crate::core::database::{self, Database};
use crate::core::http::extract::{Client, Position};
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::limits::rate::Rule;
use crate::modules::history::model::ZoneError;
use crate::modules::history::model::{MAX_RANGE, RangeQuery};
use crate::modules::history::service::available;
use crate::modules::statistics::area::{Area, ceil};
use crate::modules::statistics::model::ZoneReport;
use crate::modules::statistics::report::zone_report;

/// End of what can be shown: the past is served after a delay.
fn end(app: &App) -> i64 {
    app.clock.now() - app.config.history_delay_minutes * 60
}

/// The zone and the period that are really counted, on the common grid.
pub fn area(app: &App, center: Position, radius: f64, period: (i64, i64)) -> Area {
    Area::new((center.lat, center.lon), radius, period, end(app))
}

/// The figures of a zone, read once for everyone who asks for them. Blocking.
pub fn report(
    app: &App,
    area: &Area,
    routes: &[String],
    stop: &AtomicBool,
) -> ApiResult<Arc<ZoneReport>> {
    if let Some(known) = app.zone_cache.get(area, routes) {
        return Ok(known);
    }
    let circle = area.circle().ok_or_else(|| ApiError::bad_request("this zone is too far away"))?;
    let (oldest, newest) = available(app).unwrap_or((1, 0));
    // Whole hours only: what leaves the history minute after minute would tell
    // the passages of each minute. The last second belongs to the next hour.
    let (from, to) = (area.from.max(ceil(oldest)), (area.to - 1).min(newest));
    match app.history.passages(&circle, from, to, routes, stop) {
        Ok(found) => {
            let mut report = zone_report(&found, area.from, area.to - 1);
            report.coverage.to = area.to;
            let report = Arc::new(report);
            app.zone_cache.put(*area, routes.to_vec(), report.clone());
            Ok(report)
        }
        Err(ZoneError::NotReady) => {
            Err(ApiError::unavailable("the history is being prepared, try again in a few minutes"))
        }
        // Nobody reads this answer.
        Err(ZoneError::Stopped) => Err(ApiError::unavailable("stopped")),
        Err(ZoneError::Failed(error)) => Err(ApiError::internal(error)),
    }
}

pub async fn statistics(
    app: &Arc<App>,
    client: &Client,
    body: ZoneRequest,
) -> ApiResult<(Area, Arc<ZoneReport>)> {
    client.check(app, Rule::Zone)?;
    // One more hour: a month in local time can be longer than 30 times 24 hours.
    let (_, routes) = body.check(app.config.history_days * 86_400 + 3_600)?;
    let area = area(app, body.center, body.radius_meters, (body.from, body.to));
    let shared = app.clone();
    let work = move |stop: &AtomicBool| report(&shared, &area, &routes, stop);
    let report = app.reading_slots.try_run(PATIENCE, work).await?.ok_or_else(ApiError::busy)??;
    Ok((area, report))
}

/// What to read for the film of a circle.
pub fn film(app: &App, client: &Client, body: &ZoneRequest) -> ApiResult<RangeQuery> {
    if app.config.history_film != Film::All {
        return Err(ApiError::not_found("the film of a zone is turned off"));
    }
    client.check(app, Rule::History)?;
    let (circle, routes) = body.check(MAX_RANGE)?;
    let (oldest, newest) =
        available(app).ok_or_else(|| ApiError::not_found("nothing recorded yet"))?;
    Ok(RangeQuery {
        from: body.from.max(oldest),
        to: body.to.min(newest),
        step: 1,
        bbox: None,
        circle: Some(circle),
        routes,
        selection: Selection::default(),
    })
}

fn no_such() -> ApiError {
    ApiError::not_found("no such zone")
}

pub async fn list(app: &App, user_id: String) -> ApiResult<Vec<Zone>> {
    Ok(app.store(move |s| s.zones(&user_id)).await?)
}

pub async fn add(app: &App, user_id: String, body: ZoneBody) -> ApiResult<Zone> {
    let zone = body.apply(None)?;
    let row = zone.clone();
    if !app.store(move |s| s.add_zone(&user_id, &row, real_now())).await? {
        return Err(ApiError::quota("at most 10 zones"));
    }
    Ok(zone)
}

pub async fn change(app: &App, user_id: String, id: &str, body: ZoneBody) -> ApiResult<Zone> {
    let old = list(app, user_id.clone()).await?.into_iter().find(|z| z.id == id);
    let zone = body.apply(Some(old.ok_or_else(no_such)?))?;
    let row = zone.clone();
    let changed = app.store(move |s| s.update_zone(&user_id, &row)).await?;
    changed.then_some(zone).ok_or_else(no_such)
}

pub async fn delete(app: &App, user_id: String, id: String) -> ApiResult<()> {
    let deleted = app.store(move |s| s.delete_zone(&user_id, &id)).await?;
    deleted.then_some(()).ok_or_else(no_such)
}

/// For the copy of everything that is held about a user. Blocking.
pub fn exported(store: &Database, user_id: &str) -> database::Result<Vec<impl Serialize + use<>>> {
    Ok(store.zones(user_id)?.iter().map(ZoneView::from).collect())
}
