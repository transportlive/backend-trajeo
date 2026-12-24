//! GTFS-realtime as the platform writes it in JSON, reduced at once to what is
//! used. Common to all the carriers that publish it.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::carriers::model::{
    Alert, Localized, Observation, PLAUSIBLE_DELAY, Parsed, RawTripUpdate, RawVehicle, TripLink,
};
use crate::core::geo::Point5;
use crate::core::json::at_most;
use crate::core::text::shown;
use crate::core::time::parse_gtfs_date;
use crate::timetable::naming::Naming;

/// Most entities read from a feed; the largest one has 2,700.
const MAX_ENTITIES: usize = 20_000;
/// Most elements read from the lists of one entity. The longest trip has 95 stops,
/// the widest alert 102 lines and stops, and there are four languages.
const MAX_STOPS: usize = 500;
const MAX_INFORMED: usize = 2_000;
const MAX_PERIODS: usize = 50;
const MAX_LANGUAGES: usize = 8;

/// A 64-bit time: a number, a string, or `{low, high, unsigned}`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Timestamp(i64);

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TimeVisitor;

        impl<'de> Visitor<'de> for TimeVisitor {
            type Value = Timestamp;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a timestamp")
            }

            fn visit_u64<E>(self, value: u64) -> Result<Timestamp, E> {
                Ok(Timestamp(i64::try_from(value).unwrap_or(0)))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Timestamp, E> {
                Ok(Timestamp(value))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Timestamp, E> {
                Ok(Timestamp(value as i64))
            }

            fn visit_str<E>(self, value: &str) -> Result<Timestamp, E> {
                Ok(Timestamp(value.parse().unwrap_or(0)))
            }

            fn visit_unit<E>(self) -> Result<Timestamp, E> {
                Ok(Timestamp(0))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Timestamp, A::Error> {
                let (mut low, mut high) = (0i64, 0i64);
                while let Some(key) = map.next_key::<Cow<str>>()? {
                    match &*key {
                        "low" => low = map.next_value()?,
                        "high" => high = map.next_value()?,
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                // `low` is a signed 32-bit rendering of an unsigned half.
                Ok(Timestamp((high << 32) | (low & 0xffff_ffff)))
            }
        }

        deserializer.deserialize_any(TimeVisitor)
    }
}

/// Hands over the entities of a feed one by one and returns the time of the feed.
/// Together in their JSON form they would take many times their final size.
fn read_feed<'a, E: Deserialize<'a>>(
    json: &'a [u8],
    keep: impl FnMut(E),
) -> serde_json::Result<i64> {
    let mut input = serde_json::Deserializer::from_slice(json);
    let feed = Feed { keep, left: MAX_ENTITIES, entity: PhantomData };
    let time = input.deserialize_map(feed)?;
    input.end()?;
    Ok(time)
}

struct Feed<K, E> {
    keep: K,
    left: usize,
    entity: PhantomData<E>,
}

impl<'de, E: Deserialize<'de>, K: FnMut(E)> Visitor<'de> for Feed<K, E> {
    type Value = i64;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a GTFS-realtime feed")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<i64, A::Error> {
        let mut header = Header::default();
        while let Some(key) = map.next_key::<Cow<str>>()? {
            match &*key {
                "header" => header = map.next_value()?,
                "entity" => map.next_value_seed(Entities(&mut self))?,
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(header.timestamp.0)
    }
}

struct Entities<'f, K, E>(&'f mut Feed<K, E>);

impl<'de, E: Deserialize<'de>, K: FnMut(E)> DeserializeSeed<'de> for Entities<'_, K, E> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de, E: Deserialize<'de>, K: FnMut(E)> Visitor<'de> for Entities<'_, K, E> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a list of entities")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<(), A::Error> {
        while self.0.left > 0 {
            let Some(entity) = list.next_element()? else { return Ok(()) };
            self.0.left -= 1;
            (self.0.keep)(entity);
        }
        // The rest is still read: a feed cut in the middle is an error.
        while list.next_element::<IgnoredAny>()?.is_some() {}
        Ok(())
    }
}

#[derive(Deserialize, Default)]
struct Header {
    #[serde(default)]
    timestamp: Timestamp,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct TripRef<'a> {
    #[serde(borrow)]
    trip_id: Cow<'a, str>,
    #[serde(borrow)]
    route_id: Cow<'a, str>,
    #[serde(borrow)]
    start_date: Cow<'a, str>,
    schedule_relationship: u8,
}

#[derive(Deserialize)]
struct VehicleEntity<'a> {
    #[serde(borrow)]
    vehicle: Option<VehicleJson<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VehicleJson<'a> {
    #[serde(borrow, default)]
    trip: TripRef<'a>,
    position: Option<PositionJson>,
    current_stop_sequence: Option<u32>,
    current_status: Option<u8>,
    #[serde(default)]
    timestamp: Timestamp,
}

#[derive(Deserialize)]
struct PositionJson {
    latitude: f64,
    longitude: f64,
    bearing: Option<f64>,
    speed: Option<f64>,
}

/// Rough limits of the area, to discard null and absurd positions.
fn plausible(lat: f64, lon: f64) -> bool {
    (48.0..53.0).contains(&lat) && (1.5..8.0).contains(&lon)
}

pub fn vehicles(json: &[u8], naming: &Naming) -> serde_json::Result<Parsed<RawVehicle>> {
    let convert = |e: VehicleEntity| {
        let vehicle = e.vehicle?;
        let position = vehicle.position?;
        let day = parse_gtfs_date(&vehicle.trip.start_date)?;
        if vehicle.trip.trip_id.is_empty() || !plausible(position.latitude, position.longitude) {
            return None;
        }
        // The vehicle id is dropped here, on purpose: it must not go further.
        Some(RawVehicle {
            link: TripLink::Published,
            trip_id: naming.trip(&vehicle.trip.trip_id),
            route_id: naming.id(&vehicle.trip.route_id),
            day,
            point: Point5::from_degrees(position.latitude, position.longitude),
            bearing: position.bearing.filter(|b| b.is_finite()).map(|b| b.rem_euclid(360.0) as u16),
            // Already km/h, unlike what the specification says.
            speed_kmh: position
                .speed
                .filter(|s| (0.0..=150.0).contains(s))
                .map(|s| s.round() as u8),
            sequence: vehicle.current_stop_sequence,
            stopped: vehicle.current_status == Some(1),
            time: vehicle.timestamp.0,
        })
    };
    let mut items = Vec::new();
    let feed_time = read_feed(json, |entity| items.extend(convert(entity)))?;
    // The header may come last.
    for vehicle in &mut items {
        vehicle.time = match vehicle.time {
            0 => feed_time,
            time => time.min(feed_time + 60),
        };
    }
    Ok(Parsed { feed_time, items })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TripEntity<'a> {
    #[serde(borrow)]
    trip_update: Option<TripUpdateJson<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TripUpdateJson<'a> {
    #[serde(borrow, default)]
    trip: TripRef<'a>,
    #[serde(borrow, default, deserialize_with = "at_most::<_, _, MAX_STOPS>")]
    stop_time_update: Vec<StopUpdateJson<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StopUpdateJson<'a> {
    stop_sequence: Option<u32>,
    #[serde(borrow, default)]
    stop_id: Cow<'a, str>,
    #[serde(default)]
    schedule_relationship: u8,
    arrival: Option<EventJson>,
    departure: Option<EventJson>,
}

#[derive(Deserialize)]
struct EventJson {
    #[serde(default)]
    time: Timestamp,
    delay: Option<i32>,
}

const TRIP_CANCELLED: u8 = 3;
const STOP_SCHEDULED: u8 = 0;
const STOP_SKIPPED: u8 = 1;

/// `platforms` also keeps the stop ids, for the operators that announce a change
/// of platform with them.
pub fn trip_updates(
    json: &[u8],
    naming: &Naming,
    platforms: bool,
) -> serde_json::Result<Parsed<RawTripUpdate>> {
    let convert = |e: TripEntity| {
        let update = e.trip_update?;
        // `startTime` is wrong for most cancelled trips: it is not read.
        let day = parse_gtfs_date(&update.trip.start_date)?;
        if update.trip.trip_id.is_empty() {
            return None;
        }
        let mut raw = RawTripUpdate {
            trip_id: naming.trip(&update.trip.trip_id),
            day,
            cancelled: update.trip.schedule_relationship == TRIP_CANCELLED,
            observations: Vec::new(),
            skipped: Vec::new(),
            stops: Vec::new(),
        };
        for stop in update.stop_time_update {
            let Some(sequence) = stop.stop_sequence else { continue };
            if platforms && !stop.stop_id.is_empty() {
                raw.stops.push((sequence, naming.id(&stop.stop_id)));
            }
            match stop.schedule_relationship {
                STOP_SKIPPED => raw.skipped.push(sequence),
                STOP_SCHEDULED => {
                    let event = stop.departure.or(stop.arrival);
                    if let Some(EventJson { time, delay: Some(delay) }) = event
                        && PLAUSIBLE_DELAY.contains(&delay)
                    {
                        raw.observations.push(Observation { sequence, delay, time: time.0 });
                    }
                }
                _ => {}
            }
        }
        raw.observations.shrink_to_fit();
        Some(raw)
    };
    let mut items = Vec::new();
    let feed_time = read_feed(json, |entity| items.extend(convert(entity)))?;
    Ok(Parsed { feed_time, items })
}

#[derive(Deserialize)]
struct AlertEntity<'a> {
    #[serde(borrow, default)]
    id: Cow<'a, str>,
    #[serde(borrow)]
    alert: Option<AlertJson<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", bound(deserialize = "'de: 'a"))]
struct AlertJson<'a> {
    #[serde(default, deserialize_with = "at_most::<_, _, MAX_PERIODS>")]
    active_period: Vec<PeriodJson>,
    #[serde(default, deserialize_with = "at_most::<_, _, MAX_INFORMED>")]
    informed_entity: Vec<InformedJson<'a>>,
    cause: Option<u32>,
    effect: Option<u32>,
    #[serde(default)]
    url: TextJson,
    #[serde(default)]
    header_text: TextJson,
    #[serde(default)]
    description_text: TextJson,
}

#[derive(Deserialize)]
struct PeriodJson {
    #[serde(default)]
    start: Timestamp,
    #[serde(default)]
    end: Timestamp,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct InformedJson<'a> {
    #[serde(borrow)]
    route_id: Cow<'a, str>,
    #[serde(borrow)]
    stop_id: Cow<'a, str>,
    #[serde(borrow)]
    trip: TripRef<'a>,
}

#[derive(Deserialize, Default)]
struct TextJson {
    #[serde(default, deserialize_with = "at_most::<_, _, MAX_LANGUAGES>")]
    translation: Vec<TranslationJson>,
}

#[derive(Deserialize)]
struct TranslationJson {
    #[serde(default)]
    language: String,
    #[serde(default)]
    text: String,
}

/// One copy of each text of a feed: the alerts of an operator repeat most of them.
#[derive(Default)]
struct Texts(HashSet<Localized>);

impl Texts {
    fn shared(&mut self, text: TextJson) -> Localized {
        let text = text.translation.into_iter().map(|t| (t.language, shown(&t.text).into_owned()));
        let text = Localized(text.collect());
        if let Some(known) = self.0.get(&text) {
            return known.clone();
        }
        self.0.insert(text.clone());
        text
    }
}

/// 2100-01-01: later ends mean "unknown".
const FAR_FUTURE: i64 = 4_102_444_800;

pub fn alerts(json: &[u8], naming: &Naming) -> serde_json::Result<Parsed<Alert>> {
    let mut texts = Texts::default();
    let convert = |e: AlertEntity| {
        let alert = e.alert?;
        let (mut routes, mut stops, mut trips) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for entity in &alert.informed_entity {
            let trip = &entity.trip.trip_id;
            for (set, id) in [(&mut routes, &entity.route_id), (&mut stops, &entity.stop_id)] {
                if !id.is_empty() {
                    set.insert(naming.id(id));
                }
            }
            if !trip.is_empty() {
                trips.insert(naming.trip(trip));
            }
        }
        let open = |t: Timestamp| (t.0 > 0 && t.0 < FAR_FUTURE).then_some(t.0);
        Some(Alert {
            id: naming.id(&e.id),
            carrier: naming.carrier,
            periods: alert.active_period.iter().map(|p| (open(p.start), open(p.end))).collect(),
            cause: alert.cause.unwrap_or(1),
            effect: alert.effect.unwrap_or(8),
            url: texts.shared(alert.url),
            header: texts.shared(alert.header_text),
            description: texts.shared(alert.description_text),
            routes: routes.into_iter().collect(),
            stops: stops.into_iter().collect(),
            trips: trips.into_iter().collect(),
        })
    };
    let (mut items, mut convert) = (Vec::new(), convert);
    let feed_time = read_feed(json, |entity| items.extend(convert(entity)))?;
    Ok(Parsed { feed_time, items })
}

#[cfg(test)]
mod tests;
