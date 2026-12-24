//! Turns the datasets of the operator into the common form.

use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{Result, bail};

use super::dto::*;
use super::model::NAMING;
use super::placing::{Index, Place, on_map};
use super::tracking::{Tracked, Tracker};
use crate::carriers::model::*;
use crate::core::text::shown;
use crate::core::time::{Day, local_day, service_origin};
use crate::timetable::Timetable;
use crate::timetable::days::DayCache;

const MAX_VEHICLES_PER_LINE: usize = 200;
/// The operator has about 600 on the road.
const MAX_VEHICLES: usize = 5_000;
const MAX_PASSAGES: usize = 20;
/// Farther than this from its time, a trip is not proposed for a vehicle.
const GUESS_SECONDS: i64 = 1_800;
const MAX_TEXT: usize = 2_000;
const MAX_TITLE: usize = 60;

/// What is remembered from one refresh to the next.
#[derive(Default)]
pub struct StibFeeds {
    index: Index,
    tracker: Tracker,
}

impl StibFeeds {
    pub fn read(&mut self, kind: FeedKind, bytes: &[u8], context: &Context) -> Result<Realtime> {
        self.index.refresh(context.timetable);
        self.tracker.follow_timetable(context.timetable);
        let feed_time = context.now;
        Ok(match kind {
            FeedKind::Positions => {
                Realtime::Positions(Parsed { feed_time, items: self.positions(bytes, context)? })
            }
            FeedKind::WaitingTimes => {
                let items = self.passages(bytes, context.timetable)?;
                Realtime::WaitingTimes(Parsed { feed_time, items })
            }
            FeedKind::Alerts => {
                let items = self.alerts(bytes, context.timetable)?;
                Realtime::Alerts(Parsed { feed_time, items })
            }
            FeedKind::TripUpdates => bail!("not published"),
        })
    }

    fn positions(&mut self, bytes: &[u8], context: &Context) -> Result<Vec<RawVehicle>> {
        let Context { timetable: t, days, now } = *context;
        // Until three in the morning, the trips are those of the day before.
        let today = local_day(now - 3 * 3_600);
        let trips = days.get(t, today);
        let mut groups: HashMap<(u32, String), Vec<Place>> = HashMap::new();
        let mut left = MAX_VEHICLES;
        let mut seen = HashSet::new();
        for row in table::<LineRow>(bytes)? {
            let Some(route) = self.index.route(&row.lineid) else { continue };
            // One row holds the whole line.
            if !seen.insert(route) {
                continue;
            }
            let most = MAX_VEHICLES_PER_LINE.min(left);
            for item in cell::<VehicleItem>(&row.vehiclepositions, most) {
                left -= 1;
                if let Some(place) = self.index.place(t, &trips, route, &item) {
                    groups.entry((route, item.direction_id)).or_default().push(place);
                }
            }
        }
        let mut vehicles = Vec::new();
        for (group, places) in groups {
            let route_id = t.text(t.routes[group.0 as usize].id).to_owned();
            for track in self.tracker.update(t, group, places, (now, today)) {
                let pattern = &t.patterns[track.place.pattern as usize];
                let Some((point, bearing)) = on_map(t, &track.place) else { continue };
                let stopped = track.place.beyond <= 0.0;
                let next = (track.place.reached + u32::from(!stopped)).min(pattern.stop_count - 1);
                vehicles.push(RawVehicle {
                    trip_id: track.key.clone(),
                    link: TripLink::Guessed(guess(t, days, track, now)),
                    route_id: route_id.clone(),
                    day: track.day,
                    point,
                    bearing: Some(bearing),
                    speed_kmh: None,
                    sequence: Some(u32::from(
                        t.pattern_sequences[(pattern.first_stop + next) as usize],
                    )),
                    stopped,
                    time: now,
                });
            }
        }
        self.tracker.forget(now);
        Ok(vehicles)
    }

    fn passages(&self, bytes: &[u8], t: &Timetable) -> Result<Vec<Passage>> {
        let mut passages = Vec::new();
        let mut seen = HashSet::new();
        for row in table::<WaitingRow>(bytes)? {
            let Some(route) = self.index.route(&row.lineid) else { continue };
            if !seen.insert((row.pointid.clone().into_owned(), route)) {
                continue;
            }
            let route_id = t.text(t.routes[route as usize].id);
            let served = |stop: &&u32| {
                t.stop_uses(**stop).iter().any(|u| t.patterns[u.pattern as usize].route == route)
            };
            let stops: Vec<&u32> = self.index.stops(&row.pointid).iter().filter(served).collect();
            for item in cell::<PassingItem>(&row.passingtimes, MAX_PASSAGES) {
                let Ok(time) = item.expected_arrival_time.parse::<jiff::Timestamp>() else {
                    continue;
                };
                let message = item.message.and_then(|m| m.en.or(m.fr)).unwrap_or_default();
                let says = |texts: [&str; 2]| texts.contains(&message.as_str());
                // Nobody can get in this one.
                if says(["Do not embark", "Ne pas embarquer"]) {
                    continue;
                }
                let measured = !says(["Theoretical time", "Temps théorique"]);
                passages.extend(stops.iter().map(|&&stop| Passage {
                    stop_id: t.text(t.stops[stop as usize].id).to_owned(),
                    route_id: route_id.to_owned(),
                    time: time.as_second(),
                    measured,
                }));
            }
        }
        Ok(passages)
    }

    fn alerts(&self, bytes: &[u8], t: &Timetable) -> Result<Vec<Alert>> {
        let rows = table::<InformationRow>(bytes)?;
        let alerts = rows.iter().enumerate().filter_map(|(number, row)| {
            let words = cell::<Content>(&row.content, 5).into_iter().flat_map(|c| c.text).next()?;
            let texts = [("fr", words.fr), ("nl", words.nl), ("en", words.en), ("de", words.de)];
            let description: Vec<(String, String)> = texts
                .into_iter()
                .filter_map(|(language, text)| {
                    let text: String = shown(&text?).trim().chars().take(MAX_TEXT).collect();
                    (!text.is_empty()).then(|| (language.to_owned(), text))
                })
                .collect();
            if description.is_empty() {
                return None;
            }
            let header = description.iter().map(|(l, text)| (l.clone(), title(text))).collect();
            let routes: BTreeSet<String> = cell::<Reference>(&row.lines, 200)
                .iter()
                .filter_map(|line| self.index.route(&line.id))
                .map(|route| t.text(t.routes[route as usize].id).to_owned())
                .collect();
            let stops: BTreeSet<String> = cell::<Reference>(&row.points, 1_000)
                .iter()
                .flat_map(|point| self.index.stops(&point.id))
                .map(|&stop| t.text(t.stops[stop as usize].id).to_owned())
                .collect();
            let id = row.id.as_deref().map_or_else(|| format!("row-{number}"), str::to_owned);
            Some(Alert {
                id: NAMING.id(&id),
                carrier: NAMING.carrier,
                // No period: what is published is in force.
                periods: Vec::new(),
                cause: 1,
                effect: 8,
                header: Localized(header),
                description: Localized(description.into()),
                routes: routes.into_iter().collect(),
                stops: stops.into_iter().collect(),
                ..Alert::default()
            })
        });
        Ok(alerts.collect())
    }
}

/// The messages have no title: their first sentence, when it is short.
fn title(text: &str) -> String {
    let sentence = text.split_once(". ").map_or(text, |(first, _)| first);
    if sentence.chars().count() <= MAX_TITLE {
        return sentence.to_owned();
    }
    let cut: String = sentence.chars().take(MAX_TITLE).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(words, _)| words);
    format!("{cut}…")
}

/// The trip that should be there at this time. Kept as long as the vehicle stays
/// on the same variant, so that its next stops do not change at each refresh.
fn guess(t: &Timetable, days: &DayCache, track: &mut Tracked, now: i64) -> Option<String> {
    let Place { pattern, reached, .. } = track.place;
    if let Some((trip, chosen_for)) = &track.guess
        && *chosen_for == pattern
    {
        return Some(trip.clone());
    }
    let clock = |day: Day| now - service_origin(day);
    let trips = days.get(t, track.day);
    let nearest = trips
        .of(pattern)
        .iter()
        .map(|&trip| ((i64::from(t.departure(trip, reached)) - clock(track.day)).abs(), trip))
        .min()
        .filter(|(gap, _)| *gap <= GUESS_SECONDS);
    track.guess = nearest.map(|(_, trip)| (t.trip_id(trip), pattern));
    track.guess.as_ref().map(|(trip, _)| trip.clone())
}
