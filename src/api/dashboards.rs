//! Zones, commutes and dashboards of a signed-in user. Everything here says
//! where someone lives or goes: only the owner reads it, and nothing is logged.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Json as Body;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::accounts::{clock_text, parse_clock};
use super::error::{ApiError, ApiResult};
use super::extract::{Auth, Client, Json, Query};
use super::geocode::Position;
use super::zones::{PATIENCE, area, circle, report};
use crate::app::App;
use crate::clock::real_now;
use crate::gtfs::Timetable;
use crate::live::engine::LiveState;
use crate::random::random_id;
use crate::ratelimit::Rule;
use crate::stats::area::Area;
use crate::stats::commute::Commute as Journey;
use crate::stats::report::{Answer, Coverage, Question, answer, distinct, is_enough};
use crate::store::{Commute, Favorite, FavoriteKind, Progress, User, Zone};
use crate::time::{Day, local_day, local_time_on, month_start};

const MAX_WIDGETS: usize = 12;
const MAX_COMMUTE_ROUTES: usize = 20;

fn clean_name(text: &str) -> ApiResult<String> {
    let name = text.trim();
    let valid = (1..=60).contains(&name.chars().count()) && !name.chars().any(char::is_control);
    valid
        .then(|| name.to_owned())
        .ok_or_else(|| ApiError::bad_request("name must have 1 to 60 characters"))
}

fn no_such(what: &str) -> ApiError {
    ApiError::not_found(format!("no such {what}"))
}

pub fn zone_view(zone: &Zone) -> Value {
    json!({
        "id": zone.id,
        "name": zone.name,
        "center": {"lat": zone.lat, "lon": zone.lon},
        "radiusMeters": zone.radius,
    })
}

/// Every field is needed to create a zone, and optional to change one.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneBody {
    name: Option<String>,
    center: Option<Position>,
    radius_meters: Option<f64>,
}

impl ZoneBody {
    fn apply(self, old: Option<Zone>) -> ApiResult<Zone> {
        let missing = || ApiError::bad_request("name, center and radiusMeters are required");
        let name = self.name.or(old.as_ref().map(|z| z.name.clone())).ok_or_else(missing)?;
        let center = self
            .center
            .or(old.as_ref().map(|z| Position { lat: z.lat, lon: z.lon }))
            .ok_or_else(missing)?;
        let radius = self
            .radius_meters
            .or(old.as_ref().map(|z| f64::from(z.radius)))
            .ok_or_else(missing)?
            .round();
        circle(center, radius)?;
        Ok(Zone {
            id: old.map_or_else(random_id, |z| z.id),
            name: clean_name(&name)?,
            // About a metre: more would say nothing more.
            lat: (center.lat * 1e5).round() / 1e5,
            lon: (center.lon * 1e5).round() / 1e5,
            radius: radius as u32,
        })
    }
}

pub async fn zones(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    let list = app.store(move |s| s.zones(&user.id)).await?;
    Ok(Body(json!({"items": list.iter().map(zone_view).collect::<Vec<_>>()})))
}

pub async fn add_zone(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<ZoneBody>,
) -> ApiResult<(StatusCode, Body<Value>)> {
    let zone = body.apply(None)?;
    let view = zone_view(&zone);
    if !app.store(move |s| s.add_zone(&user.id, &zone, real_now())).await? {
        return Err(ApiError::quota("at most 10 zones"));
    }
    Ok((StatusCode::CREATED, Body(view)))
}

pub async fn change_zone(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(body): Json<ZoneBody>,
) -> ApiResult<Body<Value>> {
    let owner = user.id.clone();
    let list = app.store(move |s| s.zones(&owner)).await?;
    let old = list.into_iter().find(|z| z.id == id).ok_or_else(|| no_such("zone"))?;
    let zone = body.apply(Some(old))?;
    let view = zone_view(&zone);
    let changed = app.store(move |s| s.update_zone(&user.id, &zone)).await?;
    changed.then_some(Body(view)).ok_or_else(|| no_such("zone"))
}

pub async fn delete_zone(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let deleted = app.store(move |s| s.delete_zone(&user.id, &id)).await?;
    deleted.then_some(StatusCode::NO_CONTENT).ok_or_else(|| no_such("zone"))
}

pub fn commute_view(commute: &Commute) -> Value {
    json!({
        "id": commute.id,
        "name": commute.name,
        "fromStopId": commute.from_stop,
        "toStopId": commute.to_stop,
        "routeIds": commute.routes,
        "days": (1..=7).filter(|d| commute.days >> (d - 1) & 1 == 1).collect::<Vec<u8>>(),
        "between": [clock_text(Some(commute.from_minute)), clock_text(Some(commute.to_minute))],
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommuteBody {
    name: Option<String>,
    from_stop_id: Option<String>,
    to_stop_id: Option<String>,
    route_ids: Option<Vec<String>>,
    days: Option<Vec<u8>>,
    between: Option<[String; 2]>,
}

impl CommuteBody {
    fn apply(self, old: Option<Commute>, t: &Timetable) -> ApiResult<Commute> {
        let missing =
            || ApiError::bad_request("name, fromStopId, toStopId, days and between are required");
        let mut commute = match old {
            Some(old) => old,
            None => Commute {
                id: random_id(),
                name: self.name.clone().ok_or_else(missing)?,
                from_stop: self.from_stop_id.clone().ok_or_else(missing)?,
                to_stop: self.to_stop_id.clone().ok_or_else(missing)?,
                routes: Vec::new(),
                days: self.days.as_ref().map(|_| 0).ok_or_else(missing)?,
                from_minute: self.between.as_ref().map(|_| 0).ok_or_else(missing)?,
                to_minute: 0,
            },
        };
        if let Some(name) = self.name {
            commute.name = clean_name(&name)?;
        }
        // Only what changes is compared with the timetable: a stop saved
        // earlier may have left it since.
        for (new, slot) in
            [(self.from_stop_id, &mut commute.from_stop), (self.to_stop_id, &mut commute.to_stop)]
        {
            if let Some(id) = new {
                t.find_stop(&id).ok_or_else(|| ApiError::bad_request("unknown stop"))?;
                *slot = id;
            }
        }
        if commute.from_stop == commute.to_stop {
            return Err(ApiError::bad_request("the two stops must be different"));
        }
        if let Some(ids) = self.route_ids {
            let ids = distinct(&ids);
            if ids.len() > MAX_COMMUTE_ROUTES || ids.iter().any(|id| t.find_route(id).is_none()) {
                return Err(ApiError::bad_request("routeIds must be at most 20 known routes"));
            }
            commute.routes = ids;
        }
        if let Some(days) = self.days {
            if days.is_empty() || days.iter().any(|d| !(1..=7).contains(d)) {
                return Err(ApiError::bad_request("days go from 1 (Monday) to 7"));
            }
            commute.days = days.iter().fold(0, |bits, d| bits | 1 << (d - 1));
        }
        if let Some([from, to]) = self.between {
            commute.from_minute = parse_clock(Some(&from))?.unwrap_or(0);
            commute.to_minute = parse_clock(Some(&to))?.unwrap_or(0);
            if commute.from_minute >= commute.to_minute {
                return Err(ApiError::bad_request("between must be two times in order"));
            }
        }
        Ok(commute)
    }
}

pub async fn commutes(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    let list = app.store(move |s| s.commutes(&user.id)).await?;
    Ok(Body(json!({"items": list.iter().map(commute_view).collect::<Vec<_>>()})))
}

pub async fn add_commute(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<CommuteBody>,
) -> ApiResult<(StatusCode, Body<Value>)> {
    let commute = body.apply(None, &app.state().timetable)?;
    let view = commute_view(&commute);
    if !app.store(move |s| s.add_commute(&user.id, &commute, real_now())).await? {
        return Err(ApiError::quota("at most 5 commutes"));
    }
    Ok((StatusCode::CREATED, Body(view)))
}

pub async fn change_commute(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(body): Json<CommuteBody>,
) -> ApiResult<Body<Value>> {
    let owner = user.id.clone();
    let list = app.store(move |s| s.commutes(&owner)).await?;
    let old = list.into_iter().find(|c| c.id == id).ok_or_else(|| no_such("commute"))?;
    let commute = body.apply(Some(old), &app.state().timetable)?;
    let view = commute_view(&commute);
    let changed = app.store(move |s| s.update_commute(&user.id, &commute)).await?;
    changed.then_some(Body(view)).ok_or_else(|| no_such("commute"))
}

pub async fn delete_commute(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let deleted = app.store(move |s| s.delete_commute(&user.id, &id)).await?;
    deleted.then_some(StatusCode::NO_CONTENT).ok_or_else(|| no_such("commute"))
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum WidgetType {
    RoutePunctuality,
    RouteByHour,
    StopReliability,
    Commute,
    ZoneActivity,
    CrowdingByHour,
    Disruptions,
    Contributions,
}

impl WidgetType {
    /// Name of its only parameter.
    fn param(self) -> Option<&'static str> {
        match self {
            Self::RoutePunctuality | Self::RouteByHour | Self::CrowdingByHour => Some("routeId"),
            Self::StopReliability => Some("stopId"),
            Self::Commute => Some("commuteId"),
            Self::ZoneActivity => Some("zoneId"),
            Self::Disruptions | Self::Contributions => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Widget {
    id: String,
    #[serde(rename = "type")]
    kind: WidgetType,
    #[serde(default)]
    params: BTreeMap<String, String>,
}

impl Widget {
    /// Whose data an id designates is checked when it is read, not here.
    fn check(&self) -> ApiResult<()> {
        let short =
            |text: &str| (1..=100).contains(&text.len()) && !text.chars().any(char::is_control);
        let expected = self.kind.param();
        let valid = short(&self.id)
            && self.params.keys().map(String::as_str).eq(expected)
            && self.params.values().all(|v| short(v));
        valid.then_some(()).ok_or_else(|| {
            ApiError::bad_request(match expected {
                Some(name) => format!("this widget needs an id and one parameter, {name}"),
                None => "this widget needs an id and no parameter".to_owned(),
            })
        })
    }

    fn param(&self) -> &str {
        self.params.values().next().map_or("", String::as_str)
    }
}

/// From the favourites, for who has not arranged anything yet.
fn default_widgets(favorites: &[Favorite]) -> Vec<Widget> {
    use WidgetType::*;
    let first = |kind| favorites.iter().find(|f| f.kind == kind).map(|f| f.id.clone());
    let (route, stop) = (first(FavoriteKind::Route), first(FavoriteKind::Stop));
    let list = [
        ("d1", RoutePunctuality, route.clone()),
        ("d2", RouteByHour, route),
        ("d3", StopReliability, stop),
        ("d4", Disruptions, None),
        ("d5", Contributions, None),
    ];
    list.into_iter()
        .filter(|(_, kind, target)| kind.param().is_some() == target.is_some())
        .map(|(id, kind, target)| Widget {
            id: id.to_owned(),
            kind,
            params: kind.param().map(str::to_owned).zip(target).into_iter().collect(),
        })
        .collect()
}

fn widgets(saved: Option<&str>, favorites: &[Favorite]) -> Vec<Widget> {
    // A list that this version cannot read is replaced by the default one.
    let saved = saved.and_then(|text| serde_json::from_str(text).ok());
    saved.unwrap_or_else(|| default_widgets(favorites))
}

pub async fn dashboard(State(app): State<Arc<App>>, Auth(user): Auth) -> ApiResult<Body<Value>> {
    let (saved, favorites) =
        app.store(move |s| Ok((s.dashboard(&user.id)?, s.favorites(&user.id)?))).await?;
    Ok(Body(json!({"widgets": widgets(saved.as_deref(), &favorites)})))
}

#[derive(Deserialize)]
pub struct DashboardBody {
    widgets: Vec<Widget>,
}

pub async fn put_dashboard(
    State(app): State<Arc<App>>,
    Auth(user): Auth,
    Json(body): Json<DashboardBody>,
) -> ApiResult<Body<Value>> {
    if body.widgets.len() > MAX_WIDGETS {
        return Err(ApiError::quota("at most 12 widgets"));
    }
    body.widgets.iter().try_for_each(Widget::check)?;
    let ids: HashSet<&str> = body.widgets.iter().map(|w| w.id.as_str()).collect();
    if ids.len() != body.widgets.len() {
        return Err(ApiError::bad_request("widget ids must be different"));
    }
    let text = serde_json::to_string(&body.widgets).map_err(ApiError::internal)?;
    app.store(move |s| s.put_dashboard(&user.id, &text)).await?;
    Ok(Body(json!({"widgets": body.widgets})))
}

#[derive(Deserialize)]
pub struct Params {
    period: Option<String>,
}

/// What belongs to the user, read at once.
struct Owned {
    widgets: Vec<Widget>,
    /// Followed lines.
    routes: Vec<String>,
    zones: Vec<Zone>,
    commutes: Vec<Commute>,
    progress: Progress,
    /// Reports that are not settled yet.
    pending: i64,
}

#[derive(Serialize)]
struct WidgetResult {
    id: String,
    #[serde(rename = "type")]
    kind: WidgetType,
    coverage: Option<Coverage>,
    sample: u64,
    data: Option<Value>,
}

/// A stop, or the platforms of a station.
fn platforms(t: &Timetable, id: &str) -> Vec<String> {
    let mut ids = vec![id.to_owned()];
    if let Some(stop) = t.find_stop(id) {
        let name = |s: &u32| t.text(t.stops[*s as usize].id).to_owned();
        ids.extend(t.platforms(stop).iter().map(name));
    }
    ids
}

/// Alerts in force on each line, and in all.
fn alerts(state: &LiveState, routes: &[String], now: i64) -> (Vec<usize>, usize) {
    let active: Vec<_> = state.alerts.iter().filter(|a| a.is_active(now)).collect();
    let each = routes.iter().map(|r| active.iter().filter(|a| a.routes.contains(r)).count());
    let any = active.iter().filter(|a| a.routes.iter().any(|r| routes.contains(r))).count();
    (each.collect(), any)
}

fn question(widget: &Widget, owned: &Owned, t: &Timetable) -> Option<Question> {
    let id = widget.param().to_owned();
    Some(match widget.kind {
        WidgetType::RoutePunctuality => Question::RoutePunctuality { route: id },
        WidgetType::RouteByHour => Question::RouteByHour { route: id },
        WidgetType::CrowdingByHour => Question::CrowdingByHour { route: id },
        WidgetType::StopReliability => Question::StopReliability { stops: platforms(t, &id) },
        WidgetType::Disruptions => Question::Cancellations { routes: owned.routes.clone() },
        _ => return None,
    })
}

/// First day of a period. A year starts with a month: older figures are kept by
/// month.
fn first_day(now: i64, days: i32) -> Day {
    let first = local_day(now) - days + 1;
    if days > 31 { month_start(first) } else { first }
}

fn widget_area(app: &App, zone: &Zone, days: i32, now: i64) -> Area {
    let period = (local_time_on(first_day(now, days), 0), now);
    area(app, Position { lat: zone.lat, lon: zone.lon }, f64::from(zone.radius), period)
}

/// Zones of the widgets that nobody has asked for recently.
fn unread_zones(app: &App, owned: &Owned, days: i32) -> usize {
    let now = app.clock.now();
    let zones = owned.widgets.iter().filter(|w| w.kind == WidgetType::ZoneActivity);
    let zones = zones.filter_map(|w| owned.zones.iter().find(|z| z.id == w.param()));
    let areas: HashSet<Area> = zones.map(|z| widget_area(app, z, days, now)).collect();
    areas.iter().filter(|a| app.zone_cache.get(a, &[]).is_none()).count()
}

/// Blocking.
fn compute(app: &App, owned: &Owned, days: i32, stop: &AtomicBool) -> ApiResult<Vec<WidgetResult>> {
    let stopped = || ApiError::unavailable("stopped");
    let (state, now) = (app.state(), app.clock.now());
    let t = &*state.timetable;
    let first = first_day(now, days);
    let questions: Vec<Option<Question>> =
        owned.widgets.iter().map(|w| question(w, owned, t)).collect();
    let asked: Vec<Question> = questions.iter().flatten().cloned().collect();
    let (coverage, answers) =
        answer(&app.stats, &asked, first, now, || stop.load(Ordering::Relaxed))
            .ok_or_else(stopped)?;
    let mut answers = answers.into_iter();

    let mut results = Vec::with_capacity(owned.widgets.len());
    for (widget, question) in owned.widgets.iter().zip(&questions) {
        if stop.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let found = match question {
            Some(_) => answers.next(),
            None => None,
        };
        let (coverage, sample, data) = match (widget.kind, found) {
            (_, Some((sample, Answer::Cancellations(cancelled)))) => {
                let (alerts, any) = alerts(&state, &owned.routes, now);
                let rows: Vec<Value> = owned
                    .routes
                    .iter()
                    .zip(cancelled.iter().zip(&alerts))
                    .map(|(id, (c, a))| json!({"routeId": id, "cancelled": c, "alerts": a}))
                    .collect();
                let data = json!({
                    "cancelled": cancelled.iter().sum::<u32>(),
                    "alerts": any,
                    "routes": rows,
                });
                // An alert in force needs no sample.
                (Some(coverage), sample, (is_enough(sample) || any > 0).then_some(data))
            }
            (_, Some((sample, answer))) => {
                (Some(coverage), sample, is_enough(sample).then(|| json!(answer)))
            }
            (WidgetType::Commute, None) => {
                match owned.commutes.iter().find(|c| c.id == widget.param()) {
                    Some(c) => {
                        let journey = Journey {
                            from: platforms(t, &c.from_stop),
                            to: platforms(t, &c.to_stop),
                            routes: c.routes.clone(),
                            days: c.days,
                            earliest: c.from_minute,
                            latest: c.to_minute,
                        };
                        let (coverage, sample, report) =
                            journey.report(&app.stats, t, now, app.config.history_days);
                        (Some(coverage), sample, is_enough(sample).then(|| json!(report)))
                    }
                    None => (None, 0, None),
                }
            }
            (WidgetType::ZoneActivity, None) => {
                match owned.zones.iter().find(|z| z.id == widget.param()) {
                    Some(z) => {
                        // The same zone in two widgets is read once: see `report`.
                        let area = widget_area(app, z, days, now);
                        let zone = report(app, &area, &[], stop)?;
                        let data = json!({
                            "zone": area.view(),
                            "passages": zone.passages,
                            "medianDelay": zone.median_delay,
                            "hours": zone.hours,
                            "days": zone.days,
                        });
                        let data = zone.passages.map(|_| data);
                        (Some(zone.coverage), zone.passages.unwrap_or(0), data)
                    }
                    None => (None, 0, None),
                }
            }
            // The user's own counters: nothing is estimated.
            _ => {
                let reports = owned.progress.reports + owned.pending;
                let data = json!({
                    "reports": reports,
                    "confirmed": owned.progress.confirmed,
                    "confirmations": owned.progress.seconded,
                    "points": owned.progress.points,
                });
                (None, reports.max(0) as u64, Some(data))
            }
        };
        results.push(WidgetResult {
            id: widget.id.clone(),
            kind: widget.kind,
            coverage,
            sample,
            data,
        });
    }
    Ok(results)
}

pub async fn data(
    State(app): State<Arc<App>>,
    client: Client,
    Auth(user): Auth,
    Query(params): Query<Params>,
) -> ApiResult<Body<Value>> {
    let days = match params.period.as_deref() {
        Some("7d") => 7,
        Some("30d") => 30,
        Some("12m") => 365,
        _ => return Err(ApiError::bad_request("period must be 7d, 30d or 12m")),
    };
    app.limiter.check(Rule::Dashboard, &user.id).map_err(ApiError::rate_limited)?;
    // Accounts are free: they do not multiply what one address can ask.
    client.check(&app, Rule::DashboardNetwork)?;
    let User { id, .. } = user;
    let owned = app
        .store(move |s| {
            let favorites = s.favorites(&id)?;
            let routes = favorites.iter().filter(|f| f.kind == FavoriteKind::Route);
            Ok(Owned {
                widgets: widgets(s.dashboard(&id)?.as_deref(), &favorites),
                routes: routes.map(|f| f.id.clone()).collect(),
                zones: s.zones(&id)?,
                commutes: s.commutes(&id)?,
                progress: s.progress(&id)?,
                pending: s.reports_of(&id)?.len() as i64,
            })
        })
        .await?;
    // A zone costs the same here as in a question of its own.
    let unread = unread_zones(&app, &owned, days);
    if unread > 0 {
        client.ready(&app, Rule::Zone)?;
        client.charge(&app, Rule::Zone, unread as f64);
    }
    let shared = app.clone();
    let work = move |stop: &AtomicBool| compute(&shared, &owned, days, stop);
    let widgets = app.reading_slots.try_run(PATIENCE, work).await?.ok_or_else(ApiError::busy)??;
    Ok(Body(json!({
        "feedTime": app.state().feed_time,
        "demo": app.config.is_demo(),
        "widgets": widgets,
    })))
}
