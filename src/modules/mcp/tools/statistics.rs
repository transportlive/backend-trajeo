//! `punctuality_statistics`.

use std::sync::Arc;

use serde_json::{Value, json};

use super::super::dto::{Punctuality, arguments};
use super::super::model::{ToolError, ToolResult};
use super::super::text::name;
use super::{answer, items, mistake, plain};
use crate::app::App;
use crate::core::http::extract::Client;
use crate::modules::network_statistics::model::{DayFilter, Order, Period, Scope};
use crate::modules::network_statistics::service::{self, Question, Subject};

/// How many years to compare.
const YEARS: u8 = 3;

fn question(app: &App, wanted: &Punctuality) -> Result<Question, ToolError> {
    let latest = || {
        let range = plain(service::range(app)).ok()?;
        range["latest"]["month"].as_str().map(str::to_owned)
    };
    let period = wanted.period.clone().or_else(latest);
    let period = period.ok_or_else(|| mistake("no figures yet: they start after a first day"))?;
    let period = Period::parse(&period)
        .ok_or_else(|| mistake("period must be like 2027-03-05, 2027-W09, 2027-03 or 2027"))?;
    let days = match wanted.days.as_deref().unwrap_or("all") {
        "all" => DayFilter::All,
        "working" => DayFilter::Working,
        "resting" => DayFilter::Resting,
        _ => return Err(mistake("days must be all, working or resting")),
    };
    let kinds = ["train", "metro", "tram", "bus"];
    if wanted.kind.as_ref().is_some_and(|kind| !kinds.contains(&kind.as_str())) {
        return Err(mistake("kind must be train, metro, tram or bus"));
    }
    let scope = Scope { carrier: wanted.carrier.clone(), kind: wanted.kind.clone(), days };
    if let Some(id) = &wanted.line_id {
        if wanted.carrier.is_some() || wanted.kind.is_some() || wanted.ranking.is_some() {
            return Err(mistake("lineId goes with period and days only"));
        }
        let subject = service::line(app, id)?;
        return Ok(Question::Report { subject, scope, period, years: YEARS });
    }
    let order = match wanted.ranking.as_deref() {
        None => {
            let subject = Subject::Network;
            return Ok(Question::Report { subject, scope, period, years: YEARS });
        }
        Some("late") => Order::Late,
        Some("punctual") => Order::Punctual,
        Some("cancelled") => Order::Cancelled,
        Some(_) => return Err(mistake("ranking must be late, punctual or cancelled")),
    };
    let limit = wanted.limit.unwrap_or(10).clamp(1, 20);
    Ok(Question::Ranking { scope, period, order, limit })
}

/// The names of a line, bounded; the figures as they are published.
fn line(view: &Value) -> Value {
    let mut kept = view.clone();
    for field in ["shortName", "longName"] {
        kept[field] = json!(view[field].as_str().map(name));
    }
    kept
}

pub async fn punctuality(app: &Arc<App>, client: &Client, given: Value) -> ToolResult {
    let wanted: Punctuality = arguments(given)?;
    let question = question(app, &wanted)?;
    let is_ranking = matches!(question, Question::Ranking { .. });
    let found = service::answer(app, client, question, |_| false).await?;
    let body = found.body.unwrap_or_default();
    let found: Value =
        serde_json::from_slice(&body).map_err(|_| mistake("the figures cannot be read"))?;
    let value = if is_ranking {
        json!({
            "period": found["period"],
            "minimumTrips": found["minimumTrips"],
            "rankedLines": found["ranked"],
            "lines": items(&found["items"]).iter().map(line).collect::<Vec<_>>(),
        })
    } else {
        json!({
            "period": found["period"],
            "line": Some(&found["line"]).filter(|l| l.is_object()).map(line),
            "figures": found["figures"],
            "previousPeriod": found["previous"],
            "years": found["years"],
        })
    };
    let mut value = answer(app, value);
    value["units"] = json!("delays in seconds, shares from 0 to 1, null = withheld or unknown");
    Ok(value)
}
