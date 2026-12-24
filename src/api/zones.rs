//! What passed through a circle on the map. The circle may be around a home: it
//! arrives in a body and is neither logged nor kept.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use axum::Json as Body;
use axum::extract::State;
use axum::response::Response;
use serde::Deserialize;
use serde_json::{Value, json};

use super::error::{ApiError, ApiResult};
use super::extract::{Client, Json};
use super::geocode::Position;
use super::history::{available, send_frames};
use crate::app::App;
use crate::config::Film;
use crate::history::circle::{Circle, MAX_RADIUS, MIN_RADIUS};
use crate::history::recorder::{MAX_RANGE, RangeQuery};
use crate::history::zones::ZoneError;
use crate::ratelimit::Rule;
use crate::stats::area::{Area, ceil};
use crate::stats::report::{ZoneReport, distinct, zone_report};

const MAX_ROUTES: usize = 50;
/// How long a request waits for its turn.
pub const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneRequest {
    center: Position,
    radius_meters: f64,
    from: i64,
    to: i64,
    #[serde(default)]
    routes: Vec<String>,
}

pub fn circle(center: Position, radius: f64) -> ApiResult<Circle> {
    let Position { lat, lon } = center.check()?;
    Circle::new(lat, lon, radius).ok_or_else(|| {
        ApiError::bad_request(format!("radiusMeters must be between {MIN_RADIUS} and {MAX_RADIUS}"))
    })
}

/// End of what can be shown: the past is served after a delay.
fn end(app: &App) -> i64 {
    app.clock.now() - app.config.history_delay_minutes * 60
}

/// The zone and the period that are really counted, on the common grid.
pub fn area(app: &App, center: Position, radius: f64, period: (i64, i64)) -> Area {
    Area::new((center.lat, center.lon), radius, period, end(app))
}

impl ZoneRequest {
    /// The circle and the routes, for a period of at most `longest` seconds.
    fn check(&self, longest: i64) -> ApiResult<(Circle, Vec<String>)> {
        let circle = circle(self.center, self.radius_meters)?;
        if self.to < self.from || self.to.saturating_sub(self.from) > longest {
            return Err(ApiError::bad_request(format!(
                "the period must be between 0 and {longest} seconds"
            )));
        }
        let mut routes = distinct(&self.routes);
        if routes.len() > MAX_ROUTES {
            return Err(ApiError::bad_request("at most 50 routes"));
        }
        routes.sort_unstable();
        Ok((circle, routes))
    }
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
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<ZoneRequest>,
) -> ApiResult<Body<Value>> {
    client.check(&app, Rule::Zone)?;
    // One more hour: a month in local time can be longer than 30 times 24 hours.
    let (_, routes) = body.check(app.config.history_days * 86_400 + 3_600)?;
    let area = area(&app, body.center, body.radius_meters, (body.from, body.to));
    let shared = app.clone();
    let work = move |stop: &AtomicBool| report(&shared, &area, &routes, stop);
    let report = app.reading_slots.try_run(PATIENCE, work).await?.ok_or_else(ApiError::busy)??;
    Ok(Body(json!({
        "demo": app.config.is_demo(),
        "zone": area.view(),
        "coverage": report.coverage,
        "passages": report.passages,
        "medianDelay": report.median_delay,
        "vehiclesPerHour": report.hours,
        "routes": report.routes,
        "days": report.days,
    })))
}

pub async fn frames(
    State(app): State<Arc<App>>,
    client: Client,
    Json(body): Json<ZoneRequest>,
) -> ApiResult<Response> {
    if app.config.history_film != Film::All {
        return Err(ApiError::not_found("the film of a zone is turned off"));
    }
    client.check(&app, Rule::History)?;
    let (circle, routes) = body.check(MAX_RANGE)?;
    let (oldest, newest) =
        available(&app).ok_or_else(|| ApiError::not_found("nothing recorded yet"))?;
    let query = RangeQuery {
        from: body.from.max(oldest),
        to: body.to.min(newest),
        step: 1,
        bbox: None,
        circle: Some(circle),
        routes,
    };
    send_frames(app, client, query).await
}
