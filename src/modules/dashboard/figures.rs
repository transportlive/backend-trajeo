//! Computes the figures of all the widgets in one reading of the statistics.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use super::model::{Owned, Widget, WidgetType};
use super::response::{
    ContributionFigures, DisruptionFigures, RouteDisruption, WidgetFigures, WidgetResult,
    ZoneFigures,
};
use crate::app::App;
use crate::carriers::model::Capabilities;
use crate::core::http::extract::Position;
use crate::core::http::{ApiError, ApiResult};
use crate::core::time::{Day, local_day, local_time_on, month_start};
use crate::modules::carriers::service::measured;
use crate::modules::statistics::area::Area;
use crate::modules::statistics::commute::Commute as Journey;
use crate::modules::statistics::model::Answer;
use crate::modules::statistics::report::{Question, answer, is_enough};
use crate::modules::vehicles::model::LiveState;
use crate::modules::zones::model::Zone;
use crate::modules::zones::service::{area, report};
use crate::timetable::Timetable;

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
pub fn unread_zones(app: &App, owned: &Owned, days: i32) -> usize {
    let now = app.clock.now();
    let zones = owned.widgets.iter().filter(|w| w.kind == WidgetType::ZoneActivity);
    let zones = zones.filter_map(|w| owned.zones.iter().find(|z| z.id == w.param()));
    let areas: HashSet<Area> = zones.map(|z| widget_area(app, z, days, now)).collect();
    areas.iter().filter(|a| app.zone_cache.get(a, &[]).is_none()).count()
}

/// Does the carrier of a line or a stop publish what the widget shows?
fn is_available(app: &App, widget: &Widget, owned: &Owned) -> bool {
    let commute = || owned.commutes.iter().find(|c| c.id == widget.param());
    let (id, needs): (&str, fn(&Capabilities) -> bool) = match widget.kind {
        WidgetType::RoutePunctuality | WidgetType::RouteByHour | WidgetType::StopReliability => {
            (widget.param(), |c| c.delays)
        }
        WidgetType::CrowdingByHour => (widget.param(), |c| c.crowding),
        WidgetType::Commute => match commute() {
            Some(commute) => (&commute.to_stop, |c| c.delays),
            None => return true,
        },
        _ => return true,
    };
    // An id that nobody knows has no figures, for another reason.
    app.carriers.owner(id).is_none_or(|c| needs(&c.profile().capabilities))
}

/// Blocking.
pub fn compute(
    app: &App,
    owned: &Owned,
    days: i32,
    stop: &AtomicBool,
) -> ApiResult<Vec<WidgetResult>> {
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
        let available = is_available(app, widget, owned);
        let (coverage, sample, data) = match (widget.kind, found) {
            _ if !available => (None, 0, None),
            (_, Some((sample, Answer::Cancellations(cancelled)))) => {
                let (alerts, any) = alerts(&state, &owned.routes, now);
                let routes = owned
                    .routes
                    .iter()
                    .zip(cancelled.iter().zip(&alerts))
                    .map(|(id, (&cancelled, &alerts))| RouteDisruption {
                        route_id: id.clone(),
                        cancelled,
                        alerts,
                    })
                    .collect();
                let data = WidgetFigures::Disruptions(DisruptionFigures {
                    cancelled: cancelled.iter().sum(),
                    alerts: any,
                    routes,
                });
                // An alert in force needs no sample.
                (Some(coverage), sample, (is_enough(sample) || any > 0).then_some(data))
            }
            (_, Some((sample, answer))) => (
                Some(coverage),
                sample,
                is_enough(sample).then_some(WidgetFigures::Statistics(answer)),
            ),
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
                        (
                            Some(coverage),
                            sample,
                            is_enough(sample).then_some(WidgetFigures::Commute(report)),
                        )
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
                        let data = zone.passages.map(|passages| {
                            WidgetFigures::Zone(ZoneFigures {
                                carriers: measured(app),
                                zone: area.view(),
                                passages,
                                median_delay: zone.median_delay,
                                hours: zone.hours.clone(),
                                days: zone.days.clone(),
                            })
                        });
                        (Some(zone.coverage), zone.passages.unwrap_or(0), data)
                    }
                    None => (None, 0, None),
                }
            }
            // The user's own counters: nothing is estimated.
            _ => {
                let reports = owned.progress.reports + owned.pending;
                let data = WidgetFigures::Contributions(ContributionFigures {
                    reports,
                    confirmed: owned.progress.confirmed,
                    confirmations: owned.progress.seconded,
                    points: owned.progress.points,
                });
                (None, reports.max(0) as u64, Some(data))
            }
        };
        results.push(WidgetResult {
            id: widget.id.clone(),
            kind: widget.kind,
            coverage,
            available,
            sample,
            data,
        });
    }
    Ok(results)
}
