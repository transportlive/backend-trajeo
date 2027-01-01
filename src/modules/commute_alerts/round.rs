//! One round over the switches whose departure is near.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;

use super::model::{AlertRule, News, Reason, Story};
use super::news::{CANCELLED, RESTORED};
use super::watch::{Planned, Verdict, departure_of, find_again, judge, judge_ride, next_direct};
use super::words;
use crate::app::App;
use crate::carriers::selection::vehicle_kind;
use crate::core::clock::real_now;
use crate::core::database::{Database, Result as StoreResult};
use crate::core::random::random_id;
use crate::core::time::{Day, iso_weekday, local_day, local_minutes, service_origin};
use crate::modules::notifications::model::{Delivery, Letter};
use crate::modules::notifications::service::deliver;
use crate::modules::planner::service::first_way;
use crate::modules::vehicles::model::LiveState;
use crate::timetable::model::Timetable;

/// Time that a round may spend on searches: in a strike, thousands of journeys want
/// another departure at once. The others get the next direct one, which costs little, or
/// wait for a later round.
const SEARCH_TIME: Duration = Duration::from_secs(5);
/// A message waits for its search until so many seconds before the departure.
const LAST_CALL: i64 = 300;
const DAY_SECONDS: i64 = 86_400;
/// A message is of no use after its departure, but the push service needs some time.
const SHORTEST_LIFE: i64 = 60;

/// What a round did, for the measures and the tests.
#[derive(Debug, Default, PartialEq)]
pub struct Summary {
    /// Switches that were near.
    pub near: usize,
    pub searches: usize,
    pub letters: usize,
}

/// Looks, writes what was found, then sends.
pub async fn tick(app: &Arc<App>) -> anyhow::Result<Summary> {
    let (state, now) = (app.state(), app.clock.now());
    let shared = app.clone();
    let (letters, sent, summary) =
        app.store(move |store| look(&shared, store, &state, now)).await?;
    if letters.is_empty() {
        return Ok(summary);
    }
    let deliveries = deliver(app, letters).await?;
    let unsent: Vec<(String, u8)> = sent
        .into_iter()
        .zip(deliveries)
        .filter(|(_, delivery)| *delivery == Delivery::Unsent)
        .map(|(news, _)| news)
        .collect();
    app.store(move |store| store.retry_commute_news(&unsent)).await?;
    Ok(summary)
}

type Found = (Vec<Letter>, Vec<(String, u8)>, Summary);

/// Everything but the sending. Blocking.
pub fn look(app: &App, store: &Database, state: &LiveState, now: i64) -> StoreResult<Found> {
    let mut open: HashMap<(String, Day), News> = store
        .open_commute_news(now)?
        .into_iter()
        .map(|n| ((n.commute_id.clone(), n.day), n))
        .collect();
    let (today, minute) = (local_day(now), i32::from(local_minutes(now)));
    let week_day = iso_weekday(today) - 1;
    let is_plain = |day: Day| service_origin(day + 1) - service_origin(day) == DAY_SECONDS;
    let margin = if is_plain(today - 1) && is_plain(today) { 0 } else { 60 };
    let near = store.commute_rules_near(week_day, minute, margin)?;
    let mut summary = Summary { near: near.len(), ..Summary::default() };

    // A second commute with the same bus is the same news.
    let mut told: HashSet<(String, String)> =
        open.values().map(|n| (n.user_id.clone(), n.story.trip_id.clone())).collect();
    let (mut new, mut outdated) = (Vec::new(), Vec::new());
    for rule in &near {
        for day in [today, today + 1].into_iter().filter(|day| rule.includes(*day)) {
            let Some(planned) = watched(state, rule, day, now) else { continue };
            let verdict = judge(state, &planned, now);
            let key = (rule.commute.id.clone(), day);
            // The person changed the commute since: that was another bus.
            if open.get(&key).is_some_and(|n| !is_same(state, n, &planned)) {
                outdated.extend(open.remove(&key).map(|n| n.id));
            }
            match (open.get_mut(&key), verdict) {
                (Some(news), Verdict::Trouble(reason)) => news.is_broken(reason),
                (Some(news), Verdict::Runs) => news.runs(),
                (None, Verdict::Trouble(reason)) => {
                    let mut news = describe(state, rule, &planned, day, reason);
                    if !told.insert((news.user_id.clone(), news.story.trip_id.clone())) {
                        news.take();
                    }
                    new.push(news.id.clone());
                    open.insert(key, news);
                }
                _ => {}
            }
        }
    }
    for news in open.values_mut() {
        let rides = news.story.next.iter().flat_map(|way| &way.rides);
        let mut verdicts = rides.map(|ride| judge_ride(state, ride, now));
        if verdicts.any(|v| matches!(v, Verdict::Trouble(_))) {
            news.next_is_broken();
        }
    }
    summary.searches = search(app, state, open.values_mut().collect(), now);

    let mut rules: HashMap<String, AlertRule> =
        near.into_iter().map(|rule| (rule.commute.id.clone(), rule)).collect();
    let (mut letters, mut sent, mut trips) = (Vec::new(), Vec::new(), Vec::new());
    for news in open.values_mut() {
        if news.waiting == 0 {
            continue;
        }
        if !rules.contains_key(&news.commute_id) {
            // The replacement can leave after the end of the commute.
            let own = store.commute_rules(&news.user_id)?.into_iter();
            rules.extend(own.map(|rule| (rule.commute.id.clone(), rule)));
        }
        let Some(rule) = rules.get(&news.commute_id) else { continue };
        if news.is_hidden || rule.is_quiet(now) || (is_late(news) && now < news.leaves - LAST_CALL)
        {
            continue;
        }
        let what = news.take();
        letters.push(letter(rule, news, what, now, (&state.timetable, app.config.is_demo())));
        sent.push((news.id.clone(), what));
        if what == CANCELLED {
            trips.push(as_followed(news));
        }
    }
    summary.letters = letters.len();
    open.retain(|_, news| news.is_changed);
    let updated = real_now();
    open.values_mut().for_each(|news| news.updated_at = updated);
    let new: HashSet<String> = new.into_iter().collect();
    let (new, known): (Vec<&News>, Vec<&News>) = open.values().partition(|n| new.contains(&n.id));
    store.delete_commute_news(&outdated)?;
    store.save_commute_news(&new, &known)?;
    store.note_told_trips(&trips)?;
    Ok((letters, sent, summary))
}

/// No time was left to search for this one: a later round does.
fn is_late(news: &News) -> bool {
    !news.story.is_searched && !news.story.is_restored
}

/// The departure of a day, once it is time to look at it and until it leaves.
fn watched(state: &LiveState, rule: &AlertRule, day: Day, now: i64) -> Option<Planned> {
    let planned = departure_of(&state.timetable, &rule.commute, rule.departure(), day)?;
    let from = planned.leaves - i64::from(rule.settings.minutes_before) * 60;
    (from..=planned.leaves).contains(&now).then_some(planned)
}

/// By its time and its stops: a new timetable may give the trip another id.
fn is_same(state: &LiveState, news: &News, planned: &Planned) -> bool {
    let (from, to) = ends(state, planned);
    news.leaves == planned.leaves && news.story.from == from && news.story.to == to
}

fn ends(state: &LiveState, planned: &Planned) -> (String, String) {
    let t = &state.timetable;
    let pattern = t.pattern_of(planned.trip);
    let stop = |p: u32| t.text(t.stops[t.stop_at(pattern, p) as usize].name).to_owned();
    (stop(planned.board), stop(planned.alight))
}

fn describe(
    state: &LiveState,
    rule: &AlertRule,
    planned: &Planned,
    day: Day,
    reason: Reason,
) -> News {
    let t = &state.timetable;
    let route = t.route_of(planned.trip);
    let (from, to) = ends(state, planned);
    let now = real_now();
    News {
        id: random_id(),
        user_id: rule.user_id.clone(),
        commute_id: rule.commute.id.clone(),
        day,
        leaves: planned.leaves,
        arrives: planned.arrives,
        ends: planned.leaves,
        said: 0,
        waiting: CANCELLED,
        is_hidden: false,
        is_changed: true,
        created_at: now,
        updated_at: now,
        story: Story {
            reason,
            is_restored: false,
            kind: vehicle_kind(route.kind).to_owned(),
            carrier: t.carrier_of(route).to_owned(),
            route_id: t.text(route.id).to_owned(),
            line: t.text(route.short_name).to_owned(),
            headsign: t.text(t.trips[planned.trip as usize].headsign).to_owned(),
            trip_id: t.trip_id(planned.trip),
            service: planned.service,
            board: planned.board,
            alight: planned.alight,
            from,
            to,
            is_searched: false,
            next: None,
        },
    }
}

/// The two stops of the cancelled trip, and from when another one is of use.
pub fn wanted(state: &LiveState, news: &News, now: i64) -> Option<((u32, u32), i64)> {
    let story = &news.story;
    let place = (story.service, story.board, story.alight);
    let trip = find_again(&state.timetable, &story.trip_id, place)?;
    let pattern = state.timetable.pattern_of(trip.trip);
    let stop = |p: u32| state.timetable.stop_at(pattern, p);
    Some(((stop(trip.board), stop(trip.alight)), news.leaves.max(now)))
}

/// Finds the next departures, the most urgent first. Gives the number of searches.
fn search(app: &App, state: &LiveState, news: Vec<&mut News>, now: i64) -> usize {
    let mut open: Vec<&mut News> =
        news.into_iter().filter(|n| !n.story.is_restored && !n.story.is_searched).collect();
    open.sort_by_key(|n| (n.waiting == 0, n.leaves));
    let started = Instant::now();
    let mut found = HashMap::new();
    for news in open {
        let Some(question) = wanted(state, news, now) else { continue };
        if let Some(way) = found.get(&question) {
            news.next_is(Option::clone(way));
        } else if started.elapsed() <= SEARCH_TIME {
            let way = first_way(app, state, question.0, question.1);
            news.next_is(way.clone());
            found.insert(question, way);
        } else if let Some(direct) = next_direct(state, question.0, question.1) {
            news.next_is(Some(direct));
        }
        // Else in a later round, or when the person opens the alert.
    }
    found.len()
}

fn letter(
    rule: &AlertRule,
    news: &News,
    what: u8,
    now: i64,
    (t, is_demo): (&Timetable, bool),
) -> Letter {
    let (title, body) = words::message(rule, news, what, (t, is_demo));
    let until = if what == RESTORED { news.leaves } else { news.ends };
    Letter {
        user_id: news.user_id.clone(),
        title,
        body,
        data: json!({"type": "commute", "alertId": news.id}),
        life: (until - now).max(SHORTEST_LIFE) as u32,
    }
}

/// The same trip as a favourite would name it, see `notifications::notify`.
fn as_followed(news: &News) -> (String, String, String, Day) {
    let story = &news.story;
    let what = if story.reason == Reason::Trip { "cancelled" } else { "skipped" };
    let key = format!("{what}:{}:{}", story.trip_id, story.service);
    (news.user_id.clone(), key, format!("route:{}", story.route_id), local_day(news.leaves))
}
