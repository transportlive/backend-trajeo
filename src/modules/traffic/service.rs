//! Feeds the module with the live state, and answers what is around a place.

use std::sync::Arc;

use tracing::warn;

use super::follow::Reading;
use super::judge::WINDOW_SECONDS;
use super::model::State;
use super::response::{AreaView, SectionView, TrafficView};
use super::watch::{Published, Traffic};
use crate::app::App;
use crate::core::config::TrafficMode;
use crate::core::geo::{BBox, Point5, encode_polyline, simplify};
use crate::core::http::{ApiError, ApiResult};
use crate::modules::vehicles::model::{Basis, LiveState, LiveVehicle};
use crate::timetable::model::{BUS, NONE, kind_bit};

/// Only a position measured by the operator, on a trip that it names, tells how
/// a bus gets on. Trams and trains have their own track.
fn is_told(state: &LiveState, vehicle: &LiveVehicle) -> bool {
    vehicle.basis == Basis::Measured
        && vehicle.trip != NONE
        && kind_bit(state.timetable.route_of(vehicle.trip).kind) == BUS
}

/// Takes in a refresh of the live state. Blocking.
pub fn observe(traffic: &Traffic, state: &LiveState, now: i64) {
    let t = &state.timetable;
    let told: Vec<&LiveVehicle> = state.vehicles.iter().filter(|v| is_told(state, v)).collect();
    let mut parts = vec![false; t.parts.len()];
    for vehicle in &told {
        parts[t.route_of(vehicle.trip).part as usize] = true;
    }
    let readings = told.iter().map(|v| Reading {
        trip: v.trip,
        day: v.day,
        point: Point5 { lat: v.lat5, lon: v.lon5 },
        next: v.next,
        time: v.time,
    });
    traffic.observe(t, &parts, readings, now);
}

/// Follows the live state, forever. Apart from its publication, which must not
/// wait for this.
pub async fn follow(app: Arc<App>) {
    let mut refreshed = app.refreshed.subscribe();
    while refreshed.changed().await.is_ok() {
        let shared = app.clone();
        let work = move || observe(&shared.traffic, &shared.state(), shared.clock.now());
        if let Err(error) = tokio::task::spawn_blocking(work).await {
            warn!(%error, "traffic not computed");
        }
    }
}

/// The last states, when they are shown to the riders.
pub fn published(app: &App) -> ApiResult<Arc<Published>> {
    match app.traffic.mode {
        TrafficMode::On => Ok(app.traffic.published()),
        TrafficMode::Learn | TrafficMode::Off => {
            Err(ApiError::not_found("the traffic layer is off"))
        }
    }
}

pub fn view(published: &Published, area: &BBox, tolerance: f64, demo: bool) -> TrafficView {
    let (t, sections) = (&published.timetable, &published.sections);
    // From far away nobody reads the names, and they weigh more than the lines.
    let named = if tolerance < 80.0 { t.stops.len() } else { 0 };
    let name = |stop: u32| t.stops[..named].get(stop as usize).map(|s| t.text(s.name).to_owned());
    let mut total =
        AreaView { served_meters: sections.network_meters(Some(area)), ..AreaView::default() };
    let mut items = Vec::new();
    for verdict in &published.verdicts {
        let section = &sections.list[verdict.section as usize];
        let (lat, lon) = (f64::from(section.middle.lat) / 1e5, f64::from(section.middle.lon) / 1e5);
        if !area.contains(lat, lon) {
            continue;
        }
        *match verdict.state {
            State::Free => &mut total.free_meters,
            State::Slow => &mut total.slow_meters,
            State::Jammed => &mut total.jammed_meters,
        } += u64::from(section.length);
        let line = encode_polyline(&simplify(&sections.points(verdict.section), tolerance));
        items.push(SectionView::new(verdict, line, [name(section.from), name(section.to)]));
    }
    TrafficView {
        time: (published.time > 0).then_some(published.time),
        demo,
        window_minutes: WINDOW_SECONDS / 60,
        area: total,
        items,
    }
}
