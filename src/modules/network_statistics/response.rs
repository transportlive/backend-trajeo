//! Figures as they are published: rounded, and silent on small groups.

use serde::Serialize;

use super::cell::{MINIMUM, Tally};
use super::directory::Line;
use super::model::{Caveat, Cell, Period, Span, Unit};
use super::report::Figures;
use crate::core::time::{Day, format_day};

/// Shares of fewer trips are published by steps of 5 %, the others of 1 %, and
/// of 0.1 % from ten times as many.
const LARGE: u64 = 100;

/// The nearest multiple of five; `None` under five, zero included.
pub fn count(value: u64) -> Option<u64> {
    (value >= MINIMUM).then(|| (value + 2) / 5 * 5)
}

fn share(value: Option<f64>, sample: u64) -> Option<f64> {
    let steps = match sample {
        0..LARGE => 20.0,
        LARGE..1_000 => 100.0,
        _ => 1_000.0,
    };
    value.map(|v| (v * steps).round() / steps)
}

fn hundredth(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellView {
    pub trips: Option<u64>,
    pub on_time_share: Option<f64>,
    pub median_delay: Option<i32>,
    pub p90_delay: Option<i32>,
    pub cancelled: Option<u64>,
    pub cancelled_share: Option<f64>,
}

impl From<&Cell> for CellView {
    fn from(cell: &Cell) -> Self {
        let measured = cell.measured();
        let cancelled = u64::from(cell.cancelled);
        let all = measured + cancelled;
        Self {
            trips: count(measured),
            on_time_share: share(cell.on_time_share(), measured),
            median_delay: cell.quantile(50),
            p90_delay: cell.quantile(90),
            cancelled: count(cancelled),
            // A share would tell the small number that is left out.
            cancelled_share: count(cancelled).and(share(cell.cancelled_share(), all)),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FiguresView {
    #[serde(flatten)]
    pub cell: CellView,
    pub observed_share: f64,
    pub observed_days: u32,
    pub working_days: u32,
    pub carriers: Vec<String>,
}

impl From<&Figures> for FiguresView {
    fn from(figures: &Figures) -> Self {
        Self {
            cell: (&figures.cell).into(),
            observed_share: hundredth(figures.coverage),
            observed_days: figures.days,
            working_days: figures.working_days,
            carriers: figures.carriers.clone(),
        }
    }
}

/// Names of the periods around one, to move without a calendar in the app.
#[derive(Serialize)]
pub struct Related {
    day: String,
    week: String,
    month: String,
    year: String,
}

impl Related {
    pub fn to(day: Day) -> Self {
        let name = |unit| Period::of(unit, day).to_string();
        Self {
            day: name(Unit::Day),
            week: name(Unit::Week),
            month: name(Unit::Month),
            year: name(Unit::Year),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodView {
    id: String,
    unit: &'static str,
    from: String,
    to: String,
    /// Last day that is counted, when the period is not over.
    until: Option<String>,
    complete: bool,
}

impl PeriodView {
    pub fn new(period: Period, counted: Span) -> Self {
        let whole = period.span();
        let complete = counted == whole;
        Self {
            id: period.to_string(),
            unit: period.unit.name(),
            from: format_day(whole.from),
            to: format_day(whole.to),
            until: (!complete && counted.to >= whole.from).then(|| format_day(counted.to)),
            complete,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Navigation {
    pub previous: Option<String>,
    pub next: Option<String>,
    /// Periods that hold the last counted day of this one.
    pub units: Related,
}

#[derive(Serialize)]
pub struct Comparison {
    pub period: PeriodView,
    /// Absent when nothing was observed.
    pub figures: Option<FiguresView>,
    /// Empty: like is compared with like.
    pub caveats: Vec<&'static str>,
}

impl Comparison {
    pub fn new(period: PeriodView, figures: &Figures, caveats: Vec<Caveat>) -> Self {
        let observed = figures.days > 0;
        Self {
            period,
            figures: observed.then(|| figures.into()),
            caveats: caveats.into_iter().filter(|_| observed).map(Caveat::name).collect(),
        }
    }
}

#[derive(Serialize)]
pub struct PartView {
    pub period: String,
    pub figures: Option<FiguresView>,
}

#[derive(Serialize)]
pub struct HourView {
    pub hour: usize,
    #[serde(flatten)]
    pub cell: CellView,
}

/// Hours without a trip are left out.
pub fn hours(cells: &[Cell]) -> Vec<HourView> {
    let used = cells.iter().enumerate().filter(|(_, cell)| !cell.is_empty());
    used.map(|(hour, cell)| HourView { hour, cell: cell.into() }).collect()
}

/// The files only keep two counters for the hours of a line.
pub fn line_hours(hours: &[Tally]) -> Vec<HourView> {
    let used = hours.iter().enumerate().filter(|(_, tally)| tally[0] > 0);
    let view = |(hour, tally): (usize, &Tally)| {
        let trips = u64::from(tally[0]);
        let on_time = f64::from(tally[1]) / f64::from(tally[0]);
        let cell = CellView {
            trips: count(trips),
            on_time_share: count(trips).and(share(Some(on_time), trips)),
            median_delay: None,
            p90_delay: None,
            cancelled: None,
            cancelled_share: None,
        };
        HourView { hour, cell }
    };
    used.map(view).collect()
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineView {
    /// Last known id. It may have left the timetable.
    pub route_id: String,
    pub carrier_id: String,
    pub kind: String,
    pub short_name: String,
    pub long_name: String,
}

impl From<&Line> for LineView {
    fn from(line: &Line) -> Self {
        Self {
            route_id: line.id().to_owned(),
            carrier_id: line.series.carrier.clone(),
            kind: line.series.kind.clone(),
            short_name: line.short_name.clone(),
            long_name: line.long_name.clone(),
        }
    }
}

#[derive(Serialize)]
pub struct RankedView {
    #[serde(flatten)]
    pub line: LineView,
    #[serde(flatten)]
    pub cell: CellView,
}

#[derive(Serialize)]
pub struct ReportView {
    pub demo: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<LineView>,
    pub period: PeriodView,
    pub navigation: Navigation,
    pub figures: Option<FiguresView>,
    pub parts: Vec<PartView>,
    /// `None`: not kept for this question.
    pub hours: Option<Vec<HourView>>,
    pub previous: Option<Comparison>,
    pub years: Vec<Comparison>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RankingView {
    pub demo: bool,
    pub period: PeriodView,
    /// Lines with fewer measured trips are not ranked.
    pub minimum_trips: u64,
    pub ranked: usize,
    pub too_small: usize,
    pub items: Vec<RankedView>,
}

#[derive(Serialize)]
pub struct CarrierRange {
    pub id: String,
    pub from: String,
    pub to: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeView {
    pub demo: bool,
    /// First and last day with figures; absent before the first one.
    pub from: Option<String>,
    pub to: Option<String>,
    /// Trips are being counted today. Their figures come after midnight.
    pub collecting: bool,
    pub latest: Option<Related>,
    pub carriers: Vec<CarrierRange>,
}
