//! Query strings.

use serde::Deserialize;

use super::model::{DayFilter, Order, Period, Scope};
use crate::core::http::{ApiError, ApiResult};

const MAX_YEARS: u8 = 10;
const DEFAULT_YEARS: u8 = 5;
const MAX_LINES: usize = 50;
const DEFAULT_LINES: usize = 10;
pub const KINDS: [&str; 4] = ["train", "metro", "tram", "bus"];

fn period(text: &str) -> ApiResult<Period> {
    Period::parse(text).ok_or_else(|| {
        ApiError::bad_request("period must be like 2027-03-05, 2027-W09, 2027-03 or 2027")
    })
}

fn days(text: Option<&str>) -> ApiResult<DayFilter> {
    match text.unwrap_or("all") {
        "all" => Ok(DayFilter::All),
        "working" => Ok(DayFilter::Working),
        "resting" => Ok(DayFilter::Resting),
        _ => Err(ApiError::bad_request("days must be all, working or resting")),
    }
}

fn years(count: Option<u8>) -> ApiResult<u8> {
    let count = count.unwrap_or(DEFAULT_YEARS);
    let valid = (1..=MAX_YEARS).contains(&count);
    valid.then_some(count).ok_or_else(|| ApiError::bad_request("years must be 1 to 10"))
}

fn scope(carrier: Option<&str>, kind: Option<&str>, days: DayFilter) -> ApiResult<Scope> {
    let given = |text: Option<&str>| text.filter(|t| !t.is_empty()).map(str::to_owned);
    let kind = given(kind);
    if kind.as_ref().is_some_and(|kind| !KINDS.contains(&kind.as_str())) {
        return Err(ApiError::bad_request("kind must be train, metro, tram or bus"));
    }
    Ok(Scope { carrier: given(carrier), kind, days })
}

#[derive(Deserialize)]
pub struct NetworkQuery {
    period: String,
    carrier: Option<String>,
    kind: Option<String>,
    days: Option<String>,
    years: Option<u8>,
}

impl NetworkQuery {
    pub fn check(&self) -> ApiResult<(Period, Scope, u8)> {
        let days = days(self.days.as_deref())?;
        let scope = scope(self.carrier.as_deref(), self.kind.as_deref(), days)?;
        Ok((period(&self.period)?, scope, years(self.years)?))
    }
}

#[derive(Deserialize)]
pub struct LineQuery {
    period: String,
    days: Option<String>,
    years: Option<u8>,
}

impl LineQuery {
    pub fn check(&self) -> ApiResult<(Period, Scope, u8)> {
        let scope = scope(None, None, days(self.days.as_deref())?)?;
        Ok((period(&self.period)?, scope, years(self.years)?))
    }
}

#[derive(Deserialize)]
pub struct RankingQuery {
    period: String,
    carrier: Option<String>,
    kind: Option<String>,
    days: Option<String>,
    order: Option<String>,
    limit: Option<usize>,
}

impl RankingQuery {
    pub fn check(&self) -> ApiResult<(Period, Scope, Order, usize)> {
        let days = days(self.days.as_deref())?;
        let scope = scope(self.carrier.as_deref(), self.kind.as_deref(), days)?;
        let order = match self.order.as_deref().unwrap_or("late") {
            "late" => Order::Late,
            "punctual" => Order::Punctual,
            "cancelled" => Order::Cancelled,
            _ => return Err(ApiError::bad_request("order must be late, punctual or cancelled")),
        };
        let limit = self.limit.unwrap_or(DEFAULT_LINES);
        if !(1..=MAX_LINES).contains(&limit) {
            return Err(ApiError::bad_request("limit must be 1 to 50"));
        }
        Ok((period(&self.period)?, scope, order, limit))
    }
}
