//! From a question to its answer: which periods to read, and in which order.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::cell::Cell;
use super::model::{DayFilter, Order, Period, Scope, Span, Unit};
use super::recorder::NetworkStatistics;
pub use super::report::Subject;
use super::report::{ReportError, Sums, caveats};
use super::response::{
    CarrierRange, Comparison, Glance, LineView, Navigation, PartView, PeriodView, RangeView,
    RankedView, RankingView, Related, ReportView, hours, line_hours,
};
use crate::app::App;
use crate::core::http::extract::Client;
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::limits::rate::Rule;
use crate::core::time::{Day, format_day, month_start};

/// Changes with the shape or the meaning of the answers.
const REVISION: u8 = 1;
/// Ranking lines on fewer trips would rank chance, and some lines have a single
/// driver.
const RANKED_SHORT: u64 = 30;
const RANKED_LONG: u64 = 100;

#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    Report { subject: Subject, scope: Scope, period: Period, years: u8 },
    Ranking { scope: Scope, period: Period, order: Order, limit: usize },
}

/// A body and what a cache needs to know about it.
pub struct Answer {
    pub tag: String,
    /// Built from months that are over only.
    pub is_final: bool,
    /// `None`: the client has it already.
    pub body: Option<Arc<Vec<u8>>>,
}

/// The periods to read for a question.
struct Plan {
    period: Period,
    counted: Span,
    previous: Option<(Period, Span)>,
    years: Vec<(Period, Span)>,
    navigation: Navigation,
}

impl Plan {
    fn new(stats: &NetworkStatistics, question: &Question) -> Self {
        let (period, years) = match question {
            Question::Report { period, years, .. } => (*period, *years),
            Question::Ranking { period, .. } => (*period, 0),
        };
        let whole = period.span();
        // Before the first day, nothing is over: every period is empty.
        let (first, last) = stats.catalog().range().unwrap_or((Day::MAX, period.from - 1));
        let counted = Span { from: whole.from, to: whole.to.min(last) };
        let has_data = |span: Span| span.from <= last && span.to >= first;
        let part = |other: Period| (other, other.first_part(period, last));
        let is_started = counted.to >= counted.from;
        let compare =
            |other: Period| Some(part(other)).filter(|(_, span)| is_started && has_data(*span));
        let (from_year, to_year) = if first <= last {
            let year = |day| Period::of(period.unit, day).year();
            (year(first), year(last))
        } else {
            (1, 0)
        };
        let same = (from_year..=to_year).rev().filter_map(|year| {
            if year == period.year() {
                Some((period, counted))
            } else {
                compare(period.in_year(year)?)
            }
        });
        let mut compared: Vec<_> = same.filter(|(_, span)| has_data(*span)).collect();
        // The chosen year stays, even when newer ones fill the list.
        let own = compared.iter().find(|(other, _)| *other == period).copied();
        compared.truncate(usize::from(years));
        if let (Some(own), Some(last)) = (own, compared.last_mut())
            && last.0.from > own.0.from
        {
            *last = own;
        }
        let name = |other: Period| has_data(other.span()).then(|| other.to_string());
        let reference = if is_started { counted.to } else { whole.from };
        Self {
            period,
            counted,
            previous: if years == 0 { None } else { compare(period.compared()) },
            years: compared,
            navigation: Navigation {
                previous: name(period.previous()),
                next: name(period.next()),
                units: Related::to(reference),
            },
        }
    }

    fn spans(&self) -> impl Iterator<Item = Span> + '_ {
        let others = self.previous.iter().chain(&self.years).map(|(_, span)| *span);
        std::iter::once(self.counted).chain(others)
    }

    /// What reading them costs, in requests: one for each year of months.
    fn cost(&self) -> f64 {
        let months = self.spans().map(|span| (span.to - span.from).max(0) / 31 + 1);
        f64::from(months.sum::<Day>()) / 12.0
    }

    /// Identifies the answer: the question, and the state of every month behind it.
    fn tag(&self, stats: &NetworkStatistics, question: &Question, demo: bool) -> (String, bool) {
        let mut text = format!("{REVISION}{demo}{question:?}{:?}", self.navigation.next);
        text += self.navigation.previous.as_deref().unwrap_or("-");
        let mut is_final = self.counted == self.period.span();
        let catalog = stats.catalog();
        for span in self.spans() {
            text += &format!("|{}-{}", span.from, span.to);
            if span.to < span.from {
                is_final = false;
                continue;
            }
            for (month, state) in catalog.months.range(month_start(span.from)..=span.to) {
                text += &format!("{month}:{}{:x}", state.closed, state.days);
                is_final &= state.closed;
            }
        }
        drop(catalog);
        let has_names = !matches!(question, Question::Report { subject: Subject::Network, .. });
        if has_names {
            let directory = stats.directory();
            text += &format!("{}{}", directory.version(), directory.count());
        }
        let digest = Sha256::digest(text);
        let tag = digest.iter().take(12).map(|byte| format!("{byte:02x}")).collect();
        (tag, is_final)
    }
}

fn failed(error: ReportError) -> ApiError {
    match error {
        ReportError::Read(error) => ApiError::internal(error),
        ReportError::Stopped => ApiError::unavailable("stopped"),
    }
}

fn report(
    stats: &NetworkStatistics,
    plan: Plan,
    (subject, scope): (Subject, &Scope),
    demo: bool,
    stop: &AtomicBool,
) -> Result<ReportView, ReportError> {
    let parts = plan.period.parts();
    let read = |span: Span, parts: &[Period]| -> Result<Sums, ReportError> {
        stats.sums(subject, scope, span, parts, stop)
    };
    let main = read(plan.counted, &parts)?;
    let compare = |(period, span): (Period, Span)| {
        let figures = if period == plan.period {
            return Ok(Comparison::new(PeriodView::new(period, span), &main.total, Vec::new()));
        } else {
            read(span, &[])?.total
        };
        let caveats = caveats(&main.total, &figures);
        Ok::<_, ReportError>(Comparison::new(PeriodView::new(period, span), &figures, caveats))
    };
    let previous = plan.previous.map(compare).transpose()?;
    let years = plan.years.iter().copied().map(compare).collect::<Result<_, _>>()?;
    let observed = main.total.days > 0;
    let line = match subject {
        Subject::Network => None,
        Subject::Line(number) => stats.directory().line(number).map(LineView::from),
    };
    let part = |(period, figures): (&Period, &super::report::Figures)| PartView {
        period: period.to_string(),
        figures: (figures.days > 0).then(|| figures.into()),
    };
    Ok(ReportView {
        demo,
        line,
        period: PeriodView::new(plan.period, plan.counted),
        navigation: plan.navigation,
        figures: observed.then(|| (&main.total).into()),
        parts: parts.iter().zip(&main.parts).map(part).collect(),
        hours: match subject {
            Subject::Network => Some(hours(&main.hours)),
            Subject::Line(_) => main.line_hours.as_deref().map(line_hours),
        },
        previous,
        years,
    })
}

fn ranking(
    stats: &NetworkStatistics,
    plan: &Plan,
    (scope, order, limit): (&Scope, Order, usize),
    demo: bool,
    stop: &AtomicBool,
) -> Result<RankingView, ReportError> {
    let minimum_trips = match plan.period.unit {
        Unit::Day | Unit::Week => RANKED_SHORT,
        Unit::Month | Unit::Year => RANKED_LONG,
    };
    // The same sums serve every order and every length.
    let whole = Question::Ranking {
        scope: scope.clone(),
        period: plan.period,
        order: Order::Late,
        limit: 0,
    };
    let (key, _) = plan.tag(stats, &whole, demo);
    let all = match stats.sums_of_lines.get(&key) {
        Some(all) => all,
        None => {
            let all = Arc::new(stats.lines(scope, plan.counted, stop)?);
            stats.sums_of_lines.put(key, all.clone());
            all
        }
    };
    let known = all.values().filter(|cell| !cell.is_empty()).count();
    let mut ranked: Vec<(f64, u64, u32, &Cell)> = all
        .iter()
        .filter(|(_, cell)| cell.measured() >= minimum_trips)
        .map(|(number, cell)| {
            let key = match order {
                Order::Late => cell.on_time_share().unwrap_or(1.0),
                Order::Punctual => -cell.on_time_share().unwrap_or(0.0),
                Order::Cancelled => -cell.cancelled_share().unwrap_or(0.0),
            };
            (key, cell.measured(), *number, cell)
        })
        .collect();
    // At equal shares, the line with more trips first.
    ranked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    let count = ranked.len();
    let directory = stats.directory();
    let items = ranked.iter().take(limit).filter_map(|(_, _, number, cell)| {
        Some(RankedView { line: directory.line(*number)?.into(), cell: (*cell).into() })
    });
    Ok(RankingView {
        demo,
        period: PeriodView::new(plan.period, plan.counted),
        minimum_trips,
        ranked: count,
        too_small: known - count,
        items: items.collect(),
    })
}

fn to_bytes(view: &impl Serialize) -> ApiResult<Arc<Vec<u8>>> {
    Ok(Arc::new(serde_json::to_vec(view).map_err(ApiError::internal)?))
}

/// Blocking.
pub fn compute(
    stats: &NetworkStatistics,
    question: &Question,
    demo: bool,
    stop: &AtomicBool,
) -> ApiResult<Arc<Vec<u8>>> {
    let plan = Plan::new(stats, question);
    match question {
        Question::Report { subject, scope, .. } => {
            to_bytes(&report(stats, plan, (*subject, scope), demo, stop).map_err(failed)?)
        }
        Question::Ranking { scope, order, limit, .. } => {
            let how = (scope, *order, *limit);
            to_bytes(&ranking(stats, &plan, how, demo, stop).map_err(failed)?)
        }
    }
}

fn check_carrier(app: &App, scope: &Scope) -> ApiResult<()> {
    let Some(carrier) = &scope.carrier else { return Ok(()) };
    let known = app.network_statistics.catalog().carriers.contains_key(carrier)
        || app.carriers.get(carrier).is_some();
    known.then_some(()).ok_or_else(|| ApiError::bad_request("unknown carrier"))
}

/// A line by any id that it has or had.
pub fn line(app: &App, id: &str) -> ApiResult<Subject> {
    let number = app.network_statistics.directory().find(id);
    number.map(Subject::Line).ok_or_else(|| ApiError::not_found("nothing known about this line"))
}

pub async fn answer(
    app: &Arc<App>,
    client: &Client,
    question: Question,
    is_known: impl Fn(&str) -> bool,
) -> ApiResult<Answer> {
    client.check(app, Rule::Statistics)?;
    let (Question::Report { scope, .. } | Question::Ranking { scope, .. }) = &question;
    check_carrier(app, scope)?;
    let (stats, demo) = (&app.network_statistics, app.config.is_demo());
    let plan = Plan::new(stats, &question);
    let (tag, is_final) = plan.tag(stats, &question, demo);
    if is_known(&tag) {
        return Ok(Answer { tag, is_final, body: None });
    }
    if let Some(body) = stats.answers.get(&tag) {
        return Ok(Answer { tag, is_final, body: Some(body) });
    }
    // Nobody had asked for it: who changes the question each time pays more.
    client.charge(app, Rule::Statistics, plan.cost());
    let shared = app.clone();
    let work = move |stop: &AtomicBool| compute(&shared.network_statistics, &question, demo, stop);
    let body = app.statistics_slots.try_run(PATIENCE, work).await?.ok_or_else(ApiError::busy)??;
    stats.answers.put(tag.clone(), body.clone());
    Ok(Answer { tag, is_final, body: Some(body) })
}

/// A carrier or a line over the last week that was counted; `None` when nothing is
/// known. A single day of a line may be the work of one driver. Blocking.
pub fn last_week(
    app: &App,
    carrier: Option<&str>,
    line_id: Option<&str>,
    stop: &AtomicBool,
) -> ApiResult<Option<Glance>> {
    let stats = &app.network_statistics;
    let Some((_, last)) = stats.catalog().range() else { return Ok(None) };
    let subject = match line_id.map(|id| line(app, id)) {
        None => Subject::Network,
        Some(Ok(subject)) => subject,
        Some(Err(_)) => return Ok(None),
    };
    let scope = Scope { carrier: carrier.map(str::to_owned), kind: None, days: DayFilter::All };
    let span = Span { from: last - 6, to: last };
    let total = stats.sums(subject, &scope, span, &[], stop).map_err(failed)?.total;
    Ok((total.days > 0).then(|| Glance {
        demo: app.config.is_demo(),
        from: format_day(span.from),
        to: format_day(span.to),
        cell: (&total.cell).into(),
    }))
}

pub fn range(app: &App) -> RangeView {
    let stats = &app.network_statistics;
    let catalog = stats.catalog();
    let range = catalog.range();
    let carriers = catalog.carriers.iter().map(|(id, (from, to))| CarrierRange {
        id: id.clone(),
        from: format_day(*from),
        to: format_day(*to),
    });
    RangeView {
        demo: app.config.is_demo(),
        from: range.map(|(from, _)| format_day(from)),
        to: range.map(|(_, to)| format_day(to)),
        collecting: stats.is_collecting(app.clock.now()),
        latest: range.map(|(_, to)| Related::to(to)),
        carriers: carriers.collect(),
    }
}
