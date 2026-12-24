//! A circle on the map, and what crosses it.

use crate::core::geo::METERS_PER_DEGREE;

pub const MIN_RADIUS: f64 = 100.0;
pub const MAX_RADIUS: f64 = 5_000.0;

/// A circle small enough for a flat map around its centre.
#[derive(Clone, Copy, Debug)]
pub struct Circle {
    lat: f64,
    lon: f64,
    radius: f64,
    /// Metres in a degree of longitude at the centre.
    scale: f64,
}

impl Circle {
    /// `None` when the circle is too small, too large or not on Earth.
    pub fn new(lat: f64, lon: f64, radius: f64) -> Option<Self> {
        let valid = (-85.0..=85.0).contains(&lat)
            && (-180.0..=180.0).contains(&lon)
            && (MIN_RADIUS..=MAX_RADIUS).contains(&radius);
        valid.then(|| Self { lat, lon, radius, scale: METERS_PER_DEGREE * lat.to_radians().cos() })
    }

    /// Metres to the east and north of the centre.
    fn flat(&self, (lat, lon): (f64, f64)) -> (f64, f64) {
        ((lon - self.lon) * self.scale, (lat - self.lat) * METERS_PER_DEGREE)
    }

    pub fn contains(&self, lat: f64, lon: f64) -> bool {
        let (x, y) = self.flat((lat, lon));
        x.hypot(y) <= self.radius
    }

    /// South, west, north and east limits, in degrees.
    pub fn bounds(&self) -> [f64; 4] {
        let (dy, dx) = (self.radius / METERS_PER_DEGREE, self.radius / self.scale);
        [self.lat - dy, self.lon - dx, self.lat + dy, self.lon + dx]
    }

    /// Part of the straight way from `a` to `b` that lies inside: 0 is `a`, 1
    /// is `b`. Points are (latitude, longitude).
    pub fn crossing(&self, a: (f64, f64), b: (f64, f64)) -> Option<(f64, f64)> {
        let ((ax, ay), (bx, by)) = (self.flat(a), self.flat(b));
        let (dx, dy) = (bx - ax, by - ay);
        let length = dx * dx + dy * dy;
        let outside = ax * ax + ay * ay - self.radius * self.radius;
        if length == 0.0 {
            return (outside <= 0.0).then_some((0.0, 1.0));
        }
        let half = ax * dx + ay * dy;
        let square = half * half - length * outside;
        if square < 0.0 {
            return None;
        }
        let root = square.sqrt();
        let (enter, leave) = ((-half - root) / length, (-half + root) / length);
        (enter <= 1.0 && leave >= 0.0).then(|| (enter.max(0.0), leave.min(1.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_and_distances() {
        assert!(
            Circle::new(50.0, 4.0, 99.0).is_none() && Circle::new(50.0, 4.0, 5_001.0).is_none()
        );
        assert!(Circle::new(f64::NAN, 4.0, 500.0).is_none());
        let circle = Circle::new(50.0, 4.0, 1_000.0).unwrap();
        for (lat, lon) in [(50.008, 4.0), (50.0, 4.013), (50.0095, 4.0), (50.0, 4.0145)] {
            let near = crate::core::geo::distance(50.0, 4.0, lat, lon) <= 1_000.0;
            assert_eq!(circle.contains(lat, lon), near, "{lat} {lon}");
        }
        let [south, west, north, east] = circle.bounds();
        assert!(south < 49.992 && north > 50.008 && west < 3.987 && east > 4.013);
    }

    #[test]
    fn a_way_through_the_circle_is_seen_between_two_points() {
        let circle = Circle::new(50.0, 4.0, 100.0).unwrap();
        let (enter, leave) = circle.crossing((50.0, 3.99), (50.0, 4.01)).unwrap();
        assert!((enter + leave - 1.0).abs() < 1e-9 && enter > 0.4 && leave < 0.6);
        assert!(circle.crossing((50.002, 3.99), (50.002, 4.01)).is_none(), "passes beside");
        assert!(circle.crossing((50.0, 4.01), (50.0, 4.02)).is_none(), "goes away");
        assert!(circle.crossing((50.0, 3.98), (50.0, 3.99)).is_none(), "stops before");
        assert_eq!(circle.crossing((50.0, 4.0), (50.0, 4.0)), Some((0.0, 1.0)));
    }
}
