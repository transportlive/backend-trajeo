//! Where a vehicle should be, for the operators that publish no position: from
//! the timetable and the delays that they announce.

use crate::core::geo::{Point5, Track};
use crate::timetable::Timetable;

/// Positions move by steps of this many seconds, so that the map does not send
/// every vehicle again at each publication.
pub const STEP_SECONDS: i64 = 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    pub point: Point5,
    pub bearing: u16,
    /// Position of the next stop.
    pub next: u32,
    pub delay: i32,
}

/// Place of a trip. `clock` counts from the origin of its service day, and
/// `delay_at` gives the expected delay at a stop position. `None` before the
/// departure and after the arrival.
pub fn place(
    t: &Timetable,
    trip: u32,
    clock: i64,
    delay_at: impl Fn(u32) -> i32,
) -> Option<Estimate> {
    let pattern = t.pattern_of(trip);
    let last = pattern.stop_count - 1;
    let arrival = |p| i64::from(t.arrival(trip, p)) + i64::from(delay_at(p));
    // Nobody leaves before the time of the first departure.
    let departure = |p| {
        let delay = if p == 0 { delay_at(p).max(0) } else { delay_at(p) };
        i64::from(t.departure(trip, p)) + i64::from(delay)
    };
    if clock < departure(0) || clock > arrival(last) {
        return None;
    }
    let next = (1..=last).find(|&p| clock <= arrival(p))?;
    let (left, reaches) = (departure(next - 1), arrival(next));
    // Still at the previous stop: `left` is ahead, the share is zero.
    let share = if reaches > left {
        ((clock - left) as f64 / (reaches - left) as f64).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let (from, to) = (t.along(pattern, next - 1), t.along(pattern, next));
    let (point, bearing) = Track::new(&t.shape(pattern.shape)).at(from + (to - from) * share)?;
    Some(Estimate { point, bearing, next, delay: delay_at(next) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::line_timetable;

    const EIGHT: i64 = 8 * 3_600;

    /// Trip 1-A: 4.00, 4.01, 4.02, 4.03 E, every two minutes from 08:00.
    #[test]
    fn a_trip_moves_with_its_delay() {
        let t = line_timetable();
        let trip = t.find_trip("tec:1-A").unwrap();
        let lon = |clock, delay| place(&t, trip, clock, |_| delay).map(|e| e.point.lon);
        assert_eq!(lon(EIGHT + 60, 0), Some(400_500));
        assert_eq!(lon(EIGHT + 60, 60), Some(400_000));
        assert_eq!(lon(EIGHT + 180, 60), Some(401_000));
        assert_eq!((lon(EIGHT - 1, 0), lon(EIGHT + 30, 60)), (None, None), "not gone yet");
        assert_eq!(lon(EIGHT + 361, 0), None, "arrived");
        let there = place(&t, trip, EIGHT + 60, |_| 0).unwrap();
        assert_eq!((there.next, there.point.lat, there.bearing), (1, 5_000_000, 90));
        // Early by a minute: it still leaves on time.
        assert_eq!(lon(EIGHT - 30, -60), None);
    }

    #[test]
    fn delays_that_change_on_the_way() {
        let t = line_timetable();
        let trip = t.find_trip("tec:1-A").unwrap();
        // On time at A, two minutes late at B: four minutes for the first part.
        let delay = |p| if p == 0 { 0 } else { 120 };
        let there = place(&t, trip, EIGHT + 120, delay).unwrap();
        assert_eq!((there.point.lon, there.delay), (400_500, 120));
    }
}
