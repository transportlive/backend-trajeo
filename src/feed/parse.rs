//! GTFS-realtime JSON as published for LETEC, reduced at once to what is used.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

use crate::geo::Point5;
use crate::gtfs::model::strip_prefix;
use crate::time::{Day, parse_gtfs_date};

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

#[derive(Deserialize)]
struct Feed<E> {
    #[serde(default)]
    header: Header,
    #[serde(default = "Vec::new")]
    entity: Vec<E>,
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

#[derive(Clone, Debug, PartialEq)]
pub struct RawVehicle {
    pub trip_id: String,
    pub route_id: String,
    pub day: Day,
    pub point: Point5,
    pub bearing: Option<u16>,
    pub speed_kmh: Option<u8>,
    pub sequence: Option<u32>,
    pub stopped: bool,
    pub time: i64,
}

#[derive(Debug, Default)]
pub struct Parsed<T> {
    pub feed_time: i64,
    pub items: Vec<T>,
}

/// Rough limits of the area, to discard null and absurd positions.
fn plausible(lat: f64, lon: f64) -> bool {
    (48.0..53.0).contains(&lat) && (1.5..8.0).contains(&lon)
}

pub fn vehicles(json: &[u8]) -> serde_json::Result<Parsed<RawVehicle>> {
    let feed: Feed<VehicleEntity> = serde_json::from_slice(json)?;
    let feed_time = feed.header.timestamp.0;
    let items = feed
        .entity
        .into_iter()
        .filter_map(|e| {
            let vehicle = e.vehicle?;
            let position = vehicle.position?;
            let day = parse_gtfs_date(&vehicle.trip.start_date)?;
            if vehicle.trip.trip_id.is_empty() || !plausible(position.latitude, position.longitude)
            {
                return None;
            }
            // The vehicle id is dropped here, on purpose: it must not go further.
            Some(RawVehicle {
                trip_id: strip_prefix(&vehicle.trip.trip_id).to_owned(),
                route_id: strip_prefix(&vehicle.trip.route_id).to_owned(),
                day,
                point: Point5::from_degrees(position.latitude, position.longitude),
                bearing: position
                    .bearing
                    .filter(|b| b.is_finite())
                    .map(|b| b.rem_euclid(360.0) as u16),
                // Already km/h, unlike what the specification says.
                speed_kmh: position
                    .speed
                    .filter(|s| (0.0..=150.0).contains(s))
                    .map(|s| s.round() as u8),
                sequence: vehicle.current_stop_sequence,
                stopped: vehicle.current_status == Some(1),
                time: match vehicle.timestamp.0 {
                    0 => feed_time,
                    time => time.min(feed_time + 60),
                },
            })
        })
        .collect();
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
    #[serde(default)]
    stop_time_update: Vec<StopUpdateJson>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StopUpdateJson {
    stop_sequence: Option<u32>,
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observation {
    pub sequence: u32,
    pub delay: i32,
    pub time: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RawTripUpdate {
    pub trip_id: String,
    pub day: Day,
    pub cancelled: bool,
    pub observations: Vec<Observation>,
    pub skipped: Vec<u32>,
}

const TRIP_CANCELLED: u8 = 3;
const STOP_SCHEDULED: u8 = 0;
const STOP_SKIPPED: u8 = 1;
/// Delays outside this range come from a wrong trip match upstream.
pub const PLAUSIBLE_DELAY: std::ops::RangeInclusive<i32> = -1_800..=10_800;

pub fn trip_updates(json: &[u8]) -> serde_json::Result<Parsed<RawTripUpdate>> {
    let feed: Feed<TripEntity> = serde_json::from_slice(json)?;
    let items = feed
        .entity
        .into_iter()
        .filter_map(|e| {
            let update = e.trip_update?;
            // `startTime` is wrong for most cancelled trips: it is not read.
            let day = parse_gtfs_date(&update.trip.start_date)?;
            let mut raw = RawTripUpdate {
                trip_id: strip_prefix(&update.trip.trip_id).to_owned(),
                day,
                cancelled: update.trip.schedule_relationship == TRIP_CANCELLED,
                observations: Vec::new(),
                skipped: Vec::new(),
            };
            for stop in update.stop_time_update {
                let Some(sequence) = stop.stop_sequence else { continue };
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
        })
        .collect();
    Ok(Parsed { feed_time: feed.header.timestamp.0, items })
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
    #[serde(default)]
    active_period: Vec<PeriodJson>,
    #[serde(default)]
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
    #[serde(default)]
    translation: Vec<TranslationJson>,
}

#[derive(Deserialize)]
struct TranslationJson {
    #[serde(default)]
    language: String,
    #[serde(default)]
    text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Localized(Vec<(String, String)>);

impl Localized {
    /// Text in the wanted language, else French, else the first one.
    pub fn get(&self, language: &str) -> &str {
        let find = |wanted: &str| self.0.iter().find(|(l, _)| l == wanted);
        find(language).or_else(|| find("fr")).or(self.0.first()).map_or("", |(_, text)| text)
    }
}

impl From<TextJson> for Localized {
    fn from(text: TextJson) -> Self {
        Self(text.translation.into_iter().map(|t| (t.language, t.text)).collect())
    }
}

#[derive(Clone, Debug)]
pub struct Alert {
    pub id: String,
    /// Start and end; `None` = open. The feed writes the year 2200 for "no known end".
    pub periods: Vec<(Option<i64>, Option<i64>)>,
    pub cause: u32,
    pub effect: u32,
    pub url: Localized,
    pub header: Localized,
    pub description: Localized,
    pub routes: Vec<String>,
    pub stops: Vec<String>,
    pub trips: Vec<String>,
}

/// 2100-01-01: later ends mean "unknown".
const FAR_FUTURE: i64 = 4_102_444_800;

impl Alert {
    pub fn is_active(&self, now: i64) -> bool {
        self.periods.is_empty()
            || self
                .periods
                .iter()
                .any(|(start, end)| start.is_none_or(|s| s <= now) && end.is_none_or(|e| now < e))
    }

    /// Not active now, but will be.
    pub fn is_upcoming(&self, now: i64) -> bool {
        !self.is_active(now) && self.periods.iter().any(|(start, _)| start.is_some_and(|s| s > now))
    }

    /// Start of the current period.
    pub fn active_since(&self, now: i64) -> Option<i64> {
        self.periods.iter().filter_map(|(start, _)| *start).filter(|&s| s <= now).max()
    }
}

pub fn alerts(json: &[u8]) -> serde_json::Result<Parsed<Alert>> {
    let feed: Feed<AlertEntity> = serde_json::from_slice(json)?;
    let items = feed
        .entity
        .into_iter()
        .filter_map(|e| {
            let alert = e.alert?;
            let (mut routes, mut stops, mut trips) =
                (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
            for entity in &alert.informed_entity {
                for (set, id) in [
                    (&mut routes, &entity.route_id),
                    (&mut stops, &entity.stop_id),
                    (&mut trips, &entity.trip.trip_id),
                ] {
                    if !id.is_empty() {
                        set.insert(strip_prefix(id).to_owned());
                    }
                }
            }
            let open = |t: Timestamp| (t.0 > 0 && t.0 < FAR_FUTURE).then_some(t.0);
            Some(Alert {
                id: e.id.strip_prefix("rs:tec:").unwrap_or(&e.id).to_owned(),
                periods: alert.active_period.iter().map(|p| (open(p.start), open(p.end))).collect(),
                cause: alert.cause.unwrap_or(1),
                effect: alert.effect.unwrap_or(8),
                url: alert.url.into(),
                header: alert.header_text.into(),
                description: alert.description_text.into(),
                routes: routes.into_iter().collect(),
                stops: stops.into_iter().collect(),
                trips: trips.into_iter().collect(),
            })
        })
        .collect();
    Ok(Parsed { feed_time: feed.header.timestamp.0, items })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_in_all_known_forms() {
        let parse = |text: &str| serde_json::from_str::<Timestamp>(text).unwrap().0;
        assert_eq!(parse("1798052218"), 1_798_052_218);
        assert_eq!(parse(r#"{"low":1798052218,"high":0,"unsigned":true}"#), 1_798_052_218);
        // Beyond 2^31, JavaScript shows the low half as negative.
        assert_eq!(parse(r#"{"low":-1,"high":0,"unsigned":true}"#), 4_294_967_295);
        assert_eq!(parse(r#"{"low":1,"high":1}"#), 4_294_967_297);
        assert_eq!(parse(r#""12""#), 12);
        assert_eq!(parse("null"), 0);
    }

    #[test]
    fn vehicle_without_its_identifier() {
        let json = br#"{"header":{"timestamp":100},"entity":[
          {"id":"rv:tec:V1-2","vehicle":{"trip":{"tripId":"gt:tec:7-A","startDate":"20261223","routeId":"gr:tec:H1-2"},
            "position":{"latitude":50.5,"longitude":4.2,"bearing":365,"speed":36},"currentStopSequence":4,"currentStatus":1,
            "timestamp":{"low":90,"high":0,"unsigned":true},"vehicle":{"id":"V1-2"}}},
          {"vehicle":{"trip":{"tripId":"gt:tec:8-A","startDate":"20261223"},"position":{"latitude":0,"longitude":0}}},
          {"vehicle":{"trip":{"tripId":"gt:tec:9-A","startDate":""},"position":{"latitude":50.5,"longitude":4.2}}}]}"#;
        let parsed = vehicles(json).unwrap();
        assert_eq!(parsed.items.len(), 1);
        let v = &parsed.items[0];
        assert_eq!((v.trip_id.as_str(), v.route_id.as_str()), ("7-A", "H1-2"));
        assert_eq!((v.speed_kmh, v.bearing, v.time, v.stopped), (Some(36), Some(5), 90, true));
        assert!(!format!("{v:?}").contains("V1"));
    }

    #[test]
    fn trip_update_levels_are_not_mixed_up() {
        let json = br#"{"header":{"timestamp":100},"entity":[
          {"tripUpdate":{"trip":{"tripId":"gt:tec:7-A","startDate":"20261223","startTime":"05:53:00","scheduleRelationship":3}}},
          {"tripUpdate":{"trip":{"tripId":"gt:tec:8-A","startDate":"20261224"},"stopTimeUpdate":[
            {"stopSequence":1,"scheduleRelationship":0,"arrival":{"time":50,"delay":60}},
            {"stopSequence":2,"scheduleRelationship":1},
            {"stopSequence":3,"scheduleRelationship":2},
            {"stopSequence":4,"scheduleRelationship":0,"departure":{"time":90,"delay":99999}}]}}]}"#;
        let parsed = trip_updates(json).unwrap();
        assert!(parsed.items[0].cancelled);
        let second = &parsed.items[1];
        assert!(!second.cancelled);
        assert_eq!(second.skipped, vec![2]);
        assert_eq!(second.observations, vec![Observation { sequence: 1, delay: 60, time: 50 }]);
    }

    #[test]
    fn alert_periods_and_languages() {
        let json = br#"{"header":{"timestamp":100},"entity":[{"id":"rs:tec:x","alert":{
          "activePeriod":[{"start":50,"end":7258114800}],
          "informedEntity":[{"routeId":"gr:tec:H1-2","stopId":"gs:tec:S1"},{"routeId":"gr:tec:H1-2","stopId":"gs:tec:S2"}],
          "headerText":{"translation":[{"language":"fr","text":"D\u00e9viation"},{"language":"nl","text":"Omleiding"}]}}}]}"#;
        let parsed = alerts(json).unwrap();
        let alert = &parsed.items[0];
        assert_eq!(alert.periods, vec![(Some(50), None)]);
        assert!(alert.is_active(60) && !alert.is_active(40) && alert.is_upcoming(40));
        assert_eq!((alert.routes.len(), alert.stops.len()), (1, 2));
        assert_eq!((alert.header.get("nl"), alert.header.get("de")), ("Omleiding", "Déviation"));
    }
}
