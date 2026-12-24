//! Delay of a bus from its position, and expected times at the next stops.

use crate::carriers::model::PLAUSIBLE_DELAY;
use crate::core::geo::{Point5, Projection, Track};
use crate::core::time::{Day, service_origin};
use crate::timetable::Timetable;

/// Last delay measured by the operator at a stop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Known {
    pub position: u32,
    pub delay: i32,
    pub time: i64,
}

/// A measured delay says little about a trip after this long without news.
pub const KNOWN_DELAY_MAX_AGE: i64 = 1_800;

#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub point: Point5,
    pub time: i64,
    /// Stop position announced by the feed. A hint only: often off by one.
    pub hint: Option<u32>,
    pub stopped: bool,
    pub speed_kmh: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tracked {
    /// First stop position not yet passed; equal to the stop count at the end.
    pub next: u32,
    pub at_stop: bool,
    pub delay: Option<i32>,
}

/// Farther than this from its shape, a bus is on a diversion or misassigned.
const OFF_ROUTE_METERS: f64 = 250.0;
const WINDOW_OK_METERS: f64 = 120.0;
/// A stop counts as passed once the bus is this far beyond it.
const PASSED_METERS: f64 = 25.0;
const AT_STOP_METERS: f64 = 35.0;
const HINT_SPREAD: u32 = 4;
/// Some buses leave the first stop early. In the recordings the real ones are at
/// most 5 min early; beyond this limit the bus is on its way to the first stop.
const EARLIEST_START: i32 = -450;
/// Before the departure, buses park up to this far beyond the first stop.
const WAITING_METERS: f64 = 200.0;

/// Places the bus on its shape and compares the time with the timetable.
/// `known` is the operator's last delay, `previous` our own last estimate.
pub fn track(
    timetable: &Timetable,
    trip: u32,
    day: Day,
    reading: &Reading,
    known: Option<Known>,
    previous: Option<i32>,
) -> Tracked {
    let pattern = timetable.pattern_of(trip);
    let count = pattern.stop_count;
    let fallback = known.filter(|k| reading.time - k.time <= KNOWN_DELAY_MAX_AGE).map(|k| k.delay);
    let hinted = Tracked {
        next: reading.hint.unwrap_or(0).min(count),
        at_stop: reading.stopped,
        delay: fallback.or(previous),
    };

    let clock = reading.time - service_origin(day);
    let shape = Track::new(&timetable.shape(pattern.shape));
    let place = locate(timetable, trip, &shape, reading);
    if clock < i64::from(timetable.departure(trip, 0)) {
        let begun = place.map(|place| follow(timetable, trip, reading, clock, place, None, None));
        let driving = reading.speed_kmh.is_some_and(|s| s > 5)
            && place.is_some_and(|p| p.along > timetable.along(pattern, 0) + WAITING_METERS);
        let credible =
            |t: &Tracked| (t.next > 1 || driving) && t.delay.is_some_and(|d| d >= EARLIEST_START);
        // The operator assigns the bus long before the departure: until then it
        // waits nearby, or is still on its way to the first stop.
        return begun.filter(credible).unwrap_or(Tracked {
            next: 0,
            at_stop: reading.stopped && place.is_some_and(|p| p.along <= AT_STOP_METERS),
            delay: Some(0),
        });
    }
    let Some(place) = place else { return hinted };
    follow(timetable, trip, reading, clock, place, fallback, previous)
}

/// Delay of a bus found on its shape. `clock` counts from the service day origin.
fn follow(
    timetable: &Timetable,
    trip: u32,
    reading: &Reading,
    clock: i64,
    place: Projection,
    fallback: Option<i32>,
    previous: Option<i32>,
) -> Tracked {
    let pattern = timetable.pattern_of(trip);
    let count = pattern.stop_count;
    let along = |position: u32| timetable.along(pattern, position);
    let last = count - 1;

    let next = (0..count).find(|&p| along(p) + PASSED_METERS >= place.along).unwrap_or(count);
    let slow = reading.speed_kmh.is_none_or(|s| s <= 5);
    let at_stop = next < count
        && (reading.stopped || slow)
        && (along(next) - place.along).abs() <= AT_STOP_METERS;

    let arrival = |p| i64::from(timetable.arrival(trip, p));
    let departure = |p| i64::from(timetable.departure(trip, p));

    // At the end of the line the clock keeps running but the delay is settled.
    if place.along + AT_STOP_METERS >= along(last) && next >= last {
        let settled = previous.or(fallback).or(Some((clock - arrival(last)) as i32));
        return Tracked { next, at_stop, delay: settled.filter(|d| PLAUSIBLE_DELAY.contains(d)) };
    }
    let scheduled = if next == 0 {
        // Waiting at the first stop is not being early.
        departure(0).min(clock.max(arrival(0)))
    } else if at_stop {
        clock.clamp(arrival(next), departure(next).max(arrival(next)))
    } else {
        let (from, to) = (along(next - 1), along(next));
        let share =
            if to > from { ((place.along - from) / (to - from)).clamp(0.0, 1.0) } else { 1.0 };
        let (leave, reach) = (departure(next - 1), arrival(next));
        leave + ((reach - leave) as f64 * share).round() as i64
    };
    let mut delay = (clock - scheduled) as i32;
    if next == 0 || (next == 1 && place.along <= along(0) + AT_STOP_METERS) {
        delay = delay.max(0);
    }
    let delay = Some(delay).filter(|d| PLAUSIBLE_DELAY.contains(d)).or(fallback);
    Tracked { next, at_stop, delay }
}

fn locate(
    timetable: &Timetable,
    trip: u32,
    shape: &Track,
    reading: &Reading,
) -> Option<Projection> {
    let pattern = timetable.pattern_of(trip);
    let last = pattern.stop_count - 1;
    let near_hint = reading.hint.and_then(|hint| {
        let from = timetable.along(pattern, hint.saturating_sub(HINT_SPREAD).min(last));
        let to = timetable.along(pattern, (hint + HINT_SPREAD).min(last));
        shape.project(reading.point, from, to)
    });
    if let Some(place) = near_hint.filter(|p| p.offset <= WINDOW_OK_METERS) {
        return Some(place);
    }
    let anywhere = shape.project(reading.point, 0.0, shape.length());
    [near_hint, anywhere]
        .into_iter()
        .flatten()
        .min_by(|a, b| a.offset.total_cmp(&b.offset))
        .filter(|p| p.offset <= OFF_ROUTE_METERS)
}

/// Delay expected at a stop still ahead. Nobody leaves the first stop early.
pub fn delay_at(position: u32, delay: i32) -> i32 {
    if position == 0 { delay.max(0) } else { delay }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{DAY, line_timetable};

    fn reading(lon: f64, clock: i64, hint: Option<u32>) -> Reading {
        Reading {
            point: Point5::from_degrees(50.0, lon),
            time: service_origin(DAY) + clock,
            hint,
            stopped: false,
            speed_kmh: Some(30),
        }
    }

    const EIGHT: i64 = 8 * 3600;

    // Trip "tec:1-A": stops at 4.00, 4.01, 4.02, 4.03, every 2 minutes from 08:00.

    #[test]
    fn delay_is_interpolated_between_stops() {
        let t = line_timetable();
        let trip = t.find_trip("tec:1-A").unwrap();
        // Half way between the 2nd (08:02) and 3rd (08:04) stop, at 08:05.
        let tracked = track(&t, trip, DAY, &reading(4.015, EIGHT + 300, Some(2)), None, None);
        assert_eq!(tracked.next, 2);
        assert!((tracked.delay.unwrap() - 120).abs() <= 1, "{tracked:?}");
    }

    #[test]
    fn waiting_at_the_first_stop_is_on_time() {
        let t = line_timetable();
        let trip = t.find_trip("tec:1-A").unwrap();
        let early = track(&t, trip, DAY, &reading(4.0, EIGHT - 400, Some(0)), None, None);
        assert_eq!(early.delay, Some(0));
        let late = track(&t, trip, DAY, &reading(4.0, EIGHT + 90, Some(0)), None, None);
        assert_eq!(late.delay, Some(90));
    }

    #[test]
    fn delay_is_frozen_at_the_terminus() {
        let t = line_timetable();
        let trip = t.find_trip("tec:1-A").unwrap();
        let parked = track(&t, trip, DAY, &reading(4.03, EIGHT + 3_000, Some(3)), None, Some(45));
        assert_eq!(parked.delay, Some(45));
    }

    #[test]
    fn off_route_uses_the_last_known_delay_or_nothing() {
        let t = line_timetable();
        let trip = t.find_trip("tec:1-A").unwrap();
        let mut away = reading(4.015, EIGHT + 300, Some(2));
        away.point = Point5::from_degrees(50.1, 4.015);
        assert_eq!(track(&t, trip, DAY, &away, None, None).delay, None);
        let known = Known { position: 1, delay: 200, time: away.time - 60 };
        assert_eq!(track(&t, trip, DAY, &away, Some(known), None).delay, Some(200));
        let old = Known { time: away.time - 4_000, ..known };
        assert_eq!(track(&t, trip, DAY, &away, Some(old), None).delay, None);
    }

    #[test]
    fn first_stop_never_leaves_early() {
        assert_eq!(delay_at(0, -60), 0);
        assert_eq!(delay_at(3, -60), -60);
    }

    #[test]
    fn a_trip_does_not_begin_before_its_time() {
        let t = line_timetable();
        let trip = t.find_trip("tec:1-A").unwrap();
        let waiting =
            |lon, clock, hint| track(&t, trip, DAY, &reading(lon, clock, hint), None, None);
        // Parked 200 m after the first stop, shortly before the departure.
        let mut parked = reading(4.0032, EIGHT - 120, Some(1));
        parked.speed_kmh = Some(0);
        let parked = track(&t, trip, DAY, &parked, None, None);
        assert_eq!((parked.next, parked.delay), (0, Some(0)));
        // Coming from the end of the line, or from elsewhere: 20 min early is not credible.
        for tracked in [
            waiting(4.025, EIGHT - 1_200, Some(3)),
            waiting(4.03, EIGHT - 1_200, None),
            waiting(4.2, EIGHT - 1_200, Some(3)),
        ] {
            assert_eq!((tracked.next, tracked.delay), (0, Some(0)));
        }
        // Really gone, a little early: past the second stop one minute before the departure.
        let gone = waiting(4.012, EIGHT - 60, Some(2));
        assert_eq!(gone.next, 2);
        assert!(gone.delay.unwrap() < -180, "{gone:?}");
    }
}
