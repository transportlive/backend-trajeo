//! Turning the switch of a commute on and off, and reading what was found.

use std::sync::Arc;

use serde::Serialize;

use super::dto::RuleBody;
use super::model::{AlertRule, Coming, News, NewsState, RuleState, Watch};
use super::response::{AlertView, SettingsView};
use super::watch::{departure_of, speaks};
use super::{round, watch};
use crate::app::App;
use crate::carriers::model::FeedKind;
use crate::carriers::selection::vehicle_kind;
use crate::core::clock::real_now;
use crate::core::database::{self, Database};
use crate::core::http::{ApiError, ApiResult, PATIENCE};
use crate::core::time::{Day, local_day};
use crate::modules::commutes::service::list as commutes_of;
use crate::modules::planner::service::ask_first_way;
use crate::modules::vehicles::model::LiveState;

/// A commute of one day a week has its next departure within these days.
const COMING_DAYS: Day = 8;

fn no_such() -> ApiError {
    ApiError::not_found("no such alert")
}

/// The switches that are on, and the alerts of the last two days.
pub async fn list(app: &Arc<App>, user_id: String) -> ApiResult<(Vec<RuleState>, Vec<NewsState>)> {
    let read = move |s: &Database| Ok((s.commute_rules(&user_id)?, s.commute_news_of(&user_id)?));
    let (rules, news) = app.store(read).await?;
    let rules = states(app, rules).await?;
    let (state, now) = (app.state(), app.clock.now());
    let news = news.into_iter().filter(|n| !n.is_hidden).map(|n| known(&state, n, now)).collect();
    Ok((rules, news))
}

async fn states(app: &Arc<App>, rules: Vec<AlertRule>) -> ApiResult<Vec<RuleState>> {
    if rules.is_empty() {
        return Ok(Vec::new());
    }
    let (shared, state, now) = (app.clone(), app.state(), app.clock.now());
    let work =
        move |_: &_| rules.into_iter().map(|rule| coming(&shared, &state, rule, now)).collect();
    app.list_slots.try_run(PATIENCE, work).await?.ok_or_else(ApiError::busy)
}

/// The next departure that will be watched, and whether its operator speaks.
fn coming(app: &App, state: &LiveState, rule: AlertRule, now: i64) -> RuleState {
    let t = &state.timetable;
    let today = local_day(now);
    let next = (today..today + COMING_DAYS)
        .filter(|day| rule.includes(*day))
        .filter_map(|day| departure_of(t, &rule.commute, rule.departure(), day))
        .find(|planned| planned.leaves >= now);
    let Some(planned) = next else {
        return RuleState { rule, watch: Watch::NoDirect, next: None };
    };
    let route = t.route_of(planned.trip);
    let carrier = t.carrier_of(route);
    let feeds = app.carriers.get(carrier).map_or(&[][..], |c| c.feeds());
    let publishes = feeds.iter().any(|feed| feed.kind == FeedKind::TripUpdates);
    RuleState {
        rule,
        watch: match () {
            () if !publishes => Watch::NotPublished,
            () if speaks(state, carrier, now) => Watch::On,
            () => Watch::Silent,
        },
        next: Some(Coming {
            leaves: planned.leaves,
            arrives: planned.arrives,
            kind: vehicle_kind(route.kind),
            carrier: carrier.to_owned(),
            route_id: t.text(route.id).to_owned(),
            line: t.text(route.short_name).to_owned(),
            headsign: t.text(t.trips[planned.trip as usize].headsign).to_owned(),
        }),
    }
}

fn known(state: &LiveState, news: News, now: i64) -> NewsState {
    let is_fresh = speaks(state, &news.story.carrier, now);
    let mut unconfirmed: Vec<String> = Vec::new();
    for ride in news.story.next.iter().flat_map(|way| &way.rides) {
        let is_known = matches!(
            watch::judge_ride(state, ride, now),
            watch::Verdict::Unmentioned | watch::Verdict::Runs
        );
        if !is_known && !unconfirmed.contains(&ride.carrier) {
            unconfirmed.push(ride.carrier.clone());
        }
    }
    NewsState { news, is_fresh, unconfirmed }
}

/// Turns the switch of a commute on, or changes it.
pub async fn put(
    app: &Arc<App>,
    user_id: String,
    commute_id: String,
    body: RuleBody,
) -> ApiResult<RuleState> {
    let no_commute = || ApiError::not_found("no such commute");
    let own = commutes_of(app, user_id.clone()).await?;
    let commute = own.into_iter().find(|c| c.id == commute_id).ok_or_else(no_commute)?;
    let settings = body.check(&commute)?;
    let rule = AlertRule { user_id: user_id.clone(), commute, settings: settings.clone() };
    let saved = app
        .store(move |s| s.put_commute_rule(&user_id, &commute_id, &settings, real_now()))
        .await?;
    if !saved {
        return Err(no_commute());
    }
    let mut found = states(app, vec![rule]).await?;
    found.pop().ok_or_else(no_commute)
}

pub async fn delete(app: &App, user_id: String, commute_id: String) -> ApiResult<()> {
    let deleted = app.store(move |s| s.delete_commute_rule(&user_id, &commute_id)).await?;
    deleted.then_some(()).ok_or_else(no_such)
}

/// One alert, with its next departure searched now if it was not.
pub async fn one(app: &Arc<App>, user_id: String, id: String) -> ApiResult<NewsState> {
    let all = app.store(move |s| s.commute_news_of(&user_id)).await?;
    let before = all.into_iter().find(|n| n.id == id && !n.is_hidden).ok_or_else(no_such)?;
    let (state, now) = (app.state(), app.clock.now());
    let mut news = before.clone();
    // Not for a morning that is over.
    let is_open = !news.story.is_restored && !news.story.is_searched && now <= news.ends;
    if is_open && let Some((ends, time)) = round::wanted(&state, &news, now) {
        news.next_is(ask_first_way(app, ends, time).await?);
        let after = news.clone();
        app.store(move |s| s.complete_commute_news(&before, &after)).await?;
    }
    Ok(known(&state, news, now))
}

pub async fn dismiss(app: &App, user_id: String, id: String) -> ApiResult<()> {
    let now = app.clock.now();
    let dismissed = app.store(move |s| s.dismiss_commute_news(&user_id, &id, now)).await?;
    dismissed.then_some(()).ok_or_else(no_such)
}

/// For the copy of everything that is held about a user. Blocking.
pub fn exported(
    store: &Database,
    user_id: &str,
) -> database::Result<(Vec<impl Serialize + use<>>, Vec<impl Serialize + use<>>)> {
    let rules = store.commute_rules(user_id)?.iter().map(SettingsView::from).collect();
    let plain = |news| NewsState { news, is_fresh: false, unconfirmed: Vec::new() };
    let news = store.commute_news_of(user_id)?.into_iter();
    Ok((rules, news.map(|n| AlertView::from(plain(n))).collect()))
}
