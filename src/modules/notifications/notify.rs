//! Matches delays, cancellations and alerts with the favourites.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::json;
use tracing::warn;

use crate::app::App;
use crate::core::time::{Day, iso_weekday, local_day, local_minutes};
use crate::modules::favorites::model::{Favorite, FavoriteKind};
use crate::modules::notifications::model::Sending;
use crate::modules::notifications::push::{Outcome, PushMessage};
use crate::modules::notifications::texts::Language;
use crate::modules::vehicles::model::LiveState;

/// A cancelled departure or a stop not served is announced this long before.
const ANNOUNCED_AHEAD: i64 = 3_600;
/// An alert that started long ago is not news.
const ALERT_NEWS_SECONDS: i64 = 86_400;

/// A message for one user, before the check against repeats.
#[derive(Debug, PartialEq)]
pub struct Candidate {
    pub user_id: String,
    pub key: String,
    pub subject: String,
    pub delay: i64,
    pub title: String,
    pub body: String,
    pub data: serde_json::Value,
}

/// Is the favourite awake at this time? A window may cross midnight; it then
/// belongs to the day on which it started. When it ends at the time it starts,
/// it lasts 24 hours.
pub fn is_awake(favorite: &Favorite, now: i64) -> bool {
    let minute = local_minutes(now);
    let on = |day: Day| favorite.days >> (iso_weekday(day) - 1) & 1 == 1;
    let today = local_day(now);
    match (favorite.from_minute, favorite.to_minute) {
        (Some(from), Some(to)) if from >= to => {
            (minute >= from && on(today)) || (minute < to && on(today - 1))
        }
        (from, to) => {
            on(today) && from.is_none_or(|f| minute >= f) && to.is_none_or(|t| minute < t)
        }
    }
}

/// French until the accounts tell their language: this is the only place to change.
fn language_of(_: &Favorite) -> Language {
    Language::default()
}

enum What {
    /// Minutes late, and the next stop position of the bus.
    Late(i64, u32),
    Cancelled,
    /// Some stops are not served.
    Skipped,
}

struct Event {
    trip: u32,
    day: Day,
    what: What,
}

/// Everything worth telling now, whoever follows it.
fn events(state: &LiveState) -> Vec<Event> {
    let late =
        state.vehicles.iter().filter(|v| !v.stale && v.trip != crate::timetable::model::NONE);
    let late = late.filter_map(|v| {
        let minutes = i64::from(v.delay?) / 60;
        (minutes > 0).then_some(Event {
            trip: v.trip,
            day: v.day,
            what: What::Late(minutes, v.next),
        })
    });
    let cancelled = state.trips.iter().filter(|(_, s)| s.cancelled);
    let cancelled = cancelled.map(|(&(trip, day), _)| Event { trip, day, what: What::Cancelled });
    let skipped = state.trips.iter().filter(|(_, s)| !s.cancelled && !s.skipped.is_empty());
    let skipped = skipped.map(|(&(trip, day), _)| Event { trip, day, what: What::Skipped });
    late.chain(cancelled).chain(skipped).collect()
}

pub fn evaluate(state: &LiveState, favorites: &[Favorite], now: i64) -> Vec<Candidate> {
    let t = &state.timetable;
    let awake: Vec<&Favorite> = favorites.iter().filter(|f| is_awake(f, now)).collect();
    if awake.is_empty() {
        return Vec::new();
    }
    let mut by_route: HashMap<u32, Vec<Event>> = HashMap::new();
    for event in events(state) {
        by_route.entry(t.pattern_of(event.trip).route).or_default().push(event);
    }
    let mut out = Vec::new();
    for favorite in awake {
        let words = language_of(favorite);
        // Stops served by this favourite: empty for a route.
        let stops: HashSet<u32> = match favorite.kind {
            FavoriteKind::Route => HashSet::new(),
            FavoriteKind::Stop => match t.find_stop(&favorite.id) {
                Some(stop) => t.platforms(stop).iter().copied().chain([stop]).collect(),
                None => continue,
            },
        };
        let routes: HashSet<u32> = match favorite.kind {
            FavoriteKind::Route => t.find_route(&favorite.id).into_iter().collect(),
            FavoriteKind::Stop => stops
                .iter()
                .flat_map(|&s| t.stop_uses(s))
                .map(|u| t.patterns[u.pattern as usize].route)
                .collect(),
        };
        for (route, event) in
            routes.iter().flat_map(|r| by_route.get(r).into_iter().flatten().map(move |e| (r, e)))
        {
            let pattern = t.pattern_of(event.trip);
            // The position at which this user would get on.
            let position = match favorite.kind {
                FavoriteKind::Route => 0,
                FavoriteKind::Stop => {
                    let at =
                        (0..pattern.stop_count).find(|&p| stops.contains(&t.stop_at(pattern, p)));
                    let Some(at) = at else { continue };
                    at
                }
            };
            let is_skipped = favorite.kind == FavoriteKind::Stop
                && state.is_skipped(event.trip, event.day, position);
            // Within the hour: the time of the departure on a clock.
            let soon = || {
                let leaves = state.departure(event.trip, event.day, position);
                let minute = local_minutes(leaves);
                (favorite.alerts && (now..now + ANNOUNCED_AHEAD).contains(&leaves))
                    .then(|| format!("{:02}:{:02}", minute / 60, minute % 60))
            };
            let (delay, kind, headline) = match event.what {
                What::Late(minutes, next) => {
                    let wanted = favorite.delay_minutes.is_some_and(|m| minutes >= i64::from(m));
                    let gone = favorite.kind == FavoriteKind::Stop && next > position;
                    if !wanted || gone || is_skipped {
                        continue;
                    }
                    (minutes, "delay", words.late(minutes))
                }
                What::Cancelled => {
                    let Some(clock) = soon() else { continue };
                    (0, "cancelled", words.cancelled(&clock))
                }
                What::Skipped => {
                    let Some(clock) = soon().filter(|_| is_skipped) else { continue };
                    (0, "skipped", words.skipped(&clock))
                }
            };
            let line = &t.routes[*route as usize];
            let route_id = t.text(line.id);
            // Never the name of the stop: it may be read on a locked screen.
            out.push(Candidate {
                user_id: favorite.user_id.clone(),
                key: format!("{kind}:{}:{}", t.trip_id(event.trip), event.day),
                subject: format!("route:{route_id}"),
                delay,
                title: words.line(t.text(line.short_name), &headline),
                body: words.towards(t.text(t.trips[event.trip as usize].headsign)),
                data: json!({"type": kind, "routeId": route_id}),
            });
        }
        if favorite.alerts {
            alerts(state, favorite, &stops, now, &mut out);
        }
    }
    out
}

fn alerts(
    state: &LiveState,
    favorite: &Favorite,
    stops: &HashSet<u32>,
    now: i64,
    out: &mut Vec<Candidate>,
) {
    let t = &state.timetable;
    let words = language_of(favorite);
    let stop_ids: HashSet<&str> = stops.iter().map(|&s| t.text(t.stops[s as usize].id)).collect();
    for alert in state.alerts.iter().filter(|a| a.is_active(now)) {
        let concerned = match favorite.kind {
            FavoriteKind::Route => alert.routes.contains(&favorite.id),
            FavoriteKind::Stop => alert.stops.iter().any(|s| stop_ids.contains(s.as_str())),
        };
        let since = alert.active_since(now).unwrap_or(0);
        let is_news = since > favorite.created_at || now - since < ALERT_NEWS_SECONDS;
        if concerned && is_news {
            out.push(Candidate {
                user_id: favorite.user_id.clone(),
                key: format!("alert:{}", alert.id),
                subject: format!("{}:{}", favorite.kind.as_str(), favorite.id),
                delay: 0,
                title: words.alert().into(),
                body: plain_text(alert.header.get(words.code()), 180),
                data: json!({"type": "alert", "alertId": alert.id}),
            });
        }
    }
}

/// The words of an operator on a single line, without the marks that no eye sees:
/// some turn the text around or hide a part of it.
fn plain_text(text: &str, most: usize) -> String {
    let is_hidden = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let seen: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !is_hidden(*c))
        .take(20 * most)
        .collect();
    let line = seen.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(most).collect()
}

/// One pass: evaluate, drop repeats, send, forget dead tokens. What could not
/// leave is evaluated again in the next pass.
pub async fn tick(app: &Arc<App>) -> anyhow::Result<()> {
    let state = app.state();
    let now = app.clock.now();
    let (messages, claims) = app
        .store(move |store| {
            let favorites = store.notifying_favorites()?;
            let (mut messages, mut claims) = (Vec::new(), Vec::new());
            let mut devices: HashMap<String, Vec<String>> = HashMap::new();
            for candidate in evaluate(&state, &favorites, now) {
                let sending = Sending {
                    user_id: &candidate.user_id,
                    key: &candidate.key,
                    subject: &candidate.subject,
                    day: local_day(now),
                    delay: candidate.delay,
                };
                // Claimed before sending: a crash loses a message, it never repeats one.
                if !store.claim_notification(&sending)? {
                    continue;
                }
                if !devices.contains_key(&candidate.user_id) {
                    let tokens = store.devices(&candidate.user_id)?;
                    let tokens = tokens.into_iter().map(|d| d.push_token).collect();
                    devices.insert(candidate.user_id.clone(), tokens);
                }
                let before = messages.len();
                messages.extend(devices[&candidate.user_id].iter().map(|token| PushMessage {
                    to: token.clone(),
                    title: candidate.title.clone(),
                    body: candidate.body.clone(),
                    data: candidate.data.clone(),
                }));
                claims.push((candidate.user_id, candidate.key, before..messages.len()));
            }
            Ok((messages, claims))
        })
        .await?;
    if messages.is_empty() {
        return Ok(());
    }
    let outcomes = match app.push.send(&messages).await {
        Ok(outcomes) => outcomes,
        Err(error) => {
            warn!(%error, "push service not usable");
            vec![Outcome::Unsent; messages.len()]
        }
    };
    // Unless one of their devices received it: nobody gets a message twice.
    let unsent: Vec<(String, String)> = claims
        .into_iter()
        .filter(|(_, _, range)| {
            let mut own = outcomes[range.clone()].iter();
            own.clone().any(|o| *o == Outcome::Unsent) && !own.any(|o| *o == Outcome::Accepted)
        })
        .map(|(user, key, _)| (user, key))
        .collect();
    let failed = outcomes.iter().filter(|o| **o == Outcome::Failed).count();
    if failed > 0 {
        warn!(failed, "push notifications refused");
    }
    let dead: Vec<String> = messages
        .into_iter()
        .zip(outcomes)
        .filter(|(_, o)| *o == Outcome::DeadToken)
        .map(|(m, _)| m.to)
        .collect();
    let cleaned = app.store(move |store| {
        for token in &dead {
            store.delete_device(None, token)?;
        }
        for (user, key) in &unsent {
            store.release_notification(user, key)?;
        }
        Ok(())
    });
    Ok(cleaned.await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carriers::gtfs_rt::alerts as parse_alerts;
    use crate::carriers::model::{RawTripUpdate, RawVehicle};
    use crate::carriers::tec::model::IMPORT;
    use crate::core::geo::Point5;
    use crate::core::time::service_origin;
    use crate::modules::vehicles::engine::Engine;
    use crate::testing::{DAY, carriers, line_timetable};

    #[test]
    fn the_words_of_an_operator_are_cleaned() {
        assert_eq!(
            plain_text(" Travaux\r\n\n\u{202e}rue\u{0} Haute\u{200b}", 180),
            "Travaux rue Haute"
        );
        assert_eq!(plain_text(&"é".repeat(500), 180).chars().count(), 180);
    }

    const EVERY_DAY: u8 = 0b111_1111;

    fn favorite(kind: FavoriteKind, id: &str) -> Favorite {
        Favorite {
            user_id: "u".into(),
            kind,
            id: id.into(),
            alerts: true,
            delay_minutes: Some(5),
            days: EVERY_DAY,
            from_minute: None,
            to_minute: None,
            created_at: 0,
        }
    }

    fn at(hour: i64, minute: i64) -> i64 {
        service_origin(DAY) + hour * 3600 + minute * 60
    }

    /// Trip 1-A half way between B (08:02) and C (08:04), at 08:03 + `late` min.
    fn state(late: i64) -> Arc<LiveState> {
        let now = at(8, 3 + late);
        let mut engine = Engine::new(Arc::new(line_timetable()), Arc::default(), &carriers());
        engine.set_updates(
            "tec",
            now,
            vec![RawTripUpdate {
                trip_id: "tec:2-A".into(),
                day: DAY,
                cancelled: true,
                observations: vec![],
                skipped: vec![],
                ..RawTripUpdate::default()
            }],
        );
        let json = format!(
            r#"{{"entity":[{{"id":"a1","alert":{{"activePeriod":[{{"start":{}}}],
            "informedEntity":[{{"routeId":"gr:tec:R1","stopId":"gs:tec:B"}}],
            "headerText":{{"translation":[{{"language":"fr","text":"Travaux"}}]}}}}}}]}}"#,
            now - 600
        );
        engine.set_alerts("tec", now, parse_alerts(json.as_bytes(), &IMPORT.naming).unwrap().items);
        engine.set_vehicles(
            "tec",
            now,
            vec![RawVehicle {
                trip_id: "tec:1-A".into(),
                route_id: "tec:R1".into(),
                day: DAY,
                point: Point5::from_degrees(50.0, 4.015),
                bearing: None,
                speed_kmh: Some(30),
                sequence: None,
                stopped: false,
                time: now,
                ..RawVehicle::default()
            }],
        );
        engine.refresh(now)
    }

    fn keys(state: &LiveState, favorite: Favorite, now: i64) -> Vec<String> {
        let mut keys: Vec<String> =
            evaluate(state, &[favorite], now).into_iter().map(|c| c.key).collect();
        keys.sort();
        keys
    }

    #[test]
    fn route_favourite_gets_delay_cancellation_and_alert() {
        let state = state(6);
        let route = favorite(FavoriteKind::Route, "tec:R1");
        let found = evaluate(&state, std::slice::from_ref(&route), at(8, 9));
        assert_eq!(found.len(), 3);
        let delay = found.iter().find(|c| c.delay > 0).unwrap();
        assert_eq!(
            (delay.title.as_str(), delay.body.as_str()),
            ("Ligne 1 : retard 6 min", "Vers Parc")
        );
        assert!(found.iter().any(|c| c.title == "Ligne 1 : départ de 08:30 supprimé"));
        // Below the threshold, or on another line.
        let strict = Favorite { delay_minutes: Some(10), alerts: false, ..route };
        assert!(keys(&state, strict, at(8, 9)).is_empty());
        assert!(keys(&state, favorite(FavoriteKind::Route, "tec:R2"), at(8, 9)).is_empty());
    }

    #[test]
    fn stop_favourite_ignores_buses_already_gone() {
        let state = state(6);
        let gone = Favorite { alerts: false, ..favorite(FavoriteKind::Stop, "tec:s-b") };
        assert!(keys(&state, gone, at(8, 9)).is_empty());
        let ahead = Favorite { alerts: false, ..favorite(FavoriteKind::Stop, "tec:s-d") };
        assert_eq!(keys(&state, ahead, at(8, 9)), [format!("delay:tec:1-A:{DAY}")]);
        // No stop name in the text.
        let found = evaluate(&state, &[favorite(FavoriteKind::Stop, "tec:s-b")], at(8, 9));
        assert!(found.iter().all(|c| !c.body.contains("Marché") && !c.title.contains("Marché")));
    }

    #[test]
    fn time_window_and_days() {
        let base = favorite(FavoriteKind::Route, "tec:R1");
        let morning = Favorite { from_minute: Some(450), to_minute: Some(510), ..base.clone() };
        assert!(is_awake(&morning, at(8, 0)) && !is_awake(&morning, at(9, 0)));
        // DAY is a Wednesday.
        let thursday = Favorite { days: 0b000_1000, ..base.clone() };
        assert!(!is_awake(&thursday, at(8, 0)) && is_awake(&thursday, at(32, 0)));
        // Wednesday 22:00 to 02:00 still covers Thursday 01:00.
        let night =
            Favorite { days: 0b000_0100, from_minute: Some(1320), to_minute: Some(120), ..base };
        assert!(is_awake(&night, at(23, 0)) && is_awake(&night, at(25, 0)));
        assert!(!is_awake(&night, at(1, 0)) && !is_awake(&night, at(47, 0)));
    }

    #[test]
    fn a_window_that_ends_when_it_starts_lasts_a_whole_day() {
        // Wednesday 18:00 to Thursday 18:00.
        let favorite = Favorite {
            days: 0b000_0100,
            from_minute: Some(1_080),
            to_minute: Some(1_080),
            ..favorite(FavoriteKind::Route, "tec:R1")
        };
        assert!(is_awake(&favorite, at(18, 0)) && is_awake(&favorite, at(41, 59)));
        assert!(!is_awake(&favorite, at(17, 59)) && !is_awake(&favorite, at(42, 0)));
    }

    #[test]
    fn a_stop_that_the_bus_skips_is_announced() {
        let now = at(8, 5);
        let mut engine = Engine::new(Arc::new(line_timetable()), Arc::default(), &carriers());
        engine.set_updates(
            "tec",
            now,
            vec![RawTripUpdate {
                trip_id: "tec:2-A".into(),
                day: DAY,
                cancelled: false,
                observations: vec![],
                skipped: vec![2],
                ..RawTripUpdate::default()
            }],
        );
        engine.set_vehicles("tec", now, vec![]);
        let state = engine.refresh(now);
        let found = evaluate(&state, &[favorite(FavoriteKind::Stop, "tec:s-b")], now);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Ligne 1 : départ de 08:32, arrêt non desservi");
        // The next stop is served, and followers of the line are left alone.
        assert!(keys(&state, favorite(FavoriteKind::Stop, "tec:s-c"), now).is_empty());
        assert!(keys(&state, favorite(FavoriteKind::Route, "tec:R1"), now).is_empty());
        let silent = Favorite { alerts: false, ..favorite(FavoriteKind::Stop, "tec:s-b") };
        assert!(keys(&state, silent, now).is_empty());
    }

    #[test]
    fn old_alerts_are_not_news() {
        let state = state(6);
        let after = Favorite {
            delay_minutes: None,
            created_at: at(8, 9),
            ..favorite(FavoriteKind::Route, "tec:R1")
        };
        // Started before the favourite, but less than a day ago.
        assert!(keys(&state, after.clone(), at(8, 9)).contains(&"alert:tec:a1".to_owned()));
        assert!(!keys(&state, after, at(8 + 26, 0)).contains(&"alert:tec:a1".to_owned()));
    }
}
