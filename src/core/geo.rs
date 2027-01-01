//! Geometry on small distances: projection on a shape, simplification, encodings.

use std::f64::consts::PI;

/// Fixed-point degrees x 1e5 (about 1.1 m), the precision of shapes and frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Point5 {
    pub lat: i32,
    pub lon: i32,
}

pub const METERS_PER_DEGREE: f64 = 111_195.0;
/// Shapes use one scale for all of Belgium (49.4 to 51.5 N). The error is below
/// 3 % and it is the same for stops and vehicles, so relative positions hold.
const SHAPE_COS_LAT: f64 = 0.6401;

impl Point5 {
    pub fn from_degrees(lat: f64, lon: f64) -> Self {
        Self { lat: (lat * 1e5).round() as i32, lon: (lon * 1e5).round() as i32 }
    }

    /// Straight-line distance in metres, on the scale of the shapes.
    pub fn away_from(self, other: Self) -> f64 {
        let (a, b) = (self.meters(), other.meters());
        (a.0 - b.0).hypot(a.1 - b.1)
    }

    fn meters(self) -> (f64, f64) {
        let scale = METERS_PER_DEGREE / 1e5;
        (f64::from(self.lon) * scale * SHAPE_COS_LAT, f64::from(self.lat) * scale)
    }
}

/// Straight-line distance in metres.
pub fn distance(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let cos = ((lat1 + lat2) / 2.0 * PI / 180.0).cos();
    let dx = (lon2 - lon1) * cos;
    let dy = lat2 - lat1;
    dx.hypot(dy) * METERS_PER_DEGREE
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projection {
    /// Distance from the start of the shape, in metres.
    pub along: f64,
    /// Distance between the point and the shape, in metres.
    pub offset: f64,
}

/// A shape in metres with cumulative distances, decoded only when needed.
pub struct Track {
    points: Vec<(f64, f64)>,
    cumulative: Vec<f64>,
}

impl Track {
    pub fn new(points: &[Point5]) -> Self {
        let points: Vec<_> = points.iter().map(|p| p.meters()).collect();
        let mut cumulative = Vec::with_capacity(points.len());
        let mut total = 0.0;
        for (i, p) in points.iter().enumerate() {
            if i > 0 {
                let q = points[i - 1];
                total += (p.0 - q.0).hypot(p.1 - q.1);
            }
            cumulative.push(total);
        }
        Self { points, cumulative }
    }

    /// Point at a distance from the start, and the heading there in degrees.
    pub fn at(&self, along: f64) -> Option<(Point5, u16)> {
        let last = self.points.len().checked_sub(1)?;
        let next = self.cumulative.partition_point(|&d| d <= along).clamp(1.min(last), last);
        let from = next.saturating_sub(1);
        let (a, b) = (self.points[from], self.points[next]);
        let length = self.cumulative[next] - self.cumulative[from];
        let share = if length > 0.0 {
            ((along - self.cumulative[from]) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let scale = 1e5 / METERS_PER_DEGREE;
        let point = Point5 {
            lat: ((a.1 + dy * share) * scale).round() as i32,
            lon: ((a.0 + dx * share) * scale / SHAPE_COS_LAT).round() as i32,
        };
        Some((point, dx.atan2(dy).to_degrees().rem_euclid(360.0) as u16 % 360))
    }

    pub fn length(&self) -> f64 {
        self.cumulative.last().copied().unwrap_or(0.0)
    }

    /// Nearest place of one segment of the shape.
    pub fn project_on(&self, segment: usize, point: Point5) -> Projection {
        let (x, y) = point.meters();
        self.project_on_segment(segment, x, y)
    }

    fn project_on_segment(&self, segment: usize, x: f64, y: f64) -> Projection {
        self.project_on_part(segment, x, y, 0.0, f64::INFINITY)
    }

    /// Nearest point of a segment, between two distances along the shape.
    fn project_on_part(&self, segment: usize, x: f64, y: f64, from: f64, to: f64) -> Projection {
        let (a, b) = (self.points[segment], self.points[segment + 1]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let squared = dx * dx + dy * dy;
        let length = squared.sqrt();
        let start = self.cumulative[segment];
        let t = if squared == 0.0 {
            0.0
        } else {
            let low = ((from - start) / length).clamp(0.0, 1.0);
            let high = ((to - start) / length).clamp(low, 1.0);
            (((x - a.0) * dx + (y - a.1) * dy) / squared).clamp(low, high)
        };
        Projection {
            along: start + t * length,
            offset: (x - (a.0 + t * dx)).hypot(y - (a.1 + t * dy)),
        }
    }

    /// Nearest position on the shape, restricted to `from..=to` metres. The
    /// window tells apart the two directions of a street used twice.
    pub fn project(&self, point: Point5, from: f64, to: f64) -> Option<Projection> {
        let (x, y) = point.meters();
        let first = self.cumulative.partition_point(|&d| d < from).saturating_sub(1);
        let mut best: Option<Projection> = None;
        for segment in first..self.points.len().saturating_sub(1) {
            if self.cumulative[segment] > to {
                break;
            }
            let candidate = self.project_on_part(segment, x, y, from, to);
            if best.is_none_or(|b| candidate.offset < b.offset) {
                best = Some(candidate);
            }
        }
        best
    }

    /// Projects stops in travel order: the total squared offset is minimal among
    /// the assignments that never go backwards. Needed because the feed has no
    /// `shape_dist_traveled`, and lines with loops pass twice at the same place.
    pub fn project_in_order(&self, stops: &[Point5]) -> Vec<f64> {
        let segments = self.points.len().saturating_sub(1);
        if segments == 0 || stops.is_empty() {
            return vec![0.0; stops.len()];
        }
        let mut cost = vec![0.0f64; segments];
        let mut last_along = vec![0.0f64; segments];
        let mut parents = vec![0u32; segments * stops.len()];
        for (i, stop) in stops.iter().enumerate() {
            let (x, y) = stop.meters();
            let mut best = f64::INFINITY;
            let mut best_at = 0u32;
            for (segment, slot) in cost.iter_mut().enumerate() {
                let place = self.project_on_segment(segment, x, y);
                // Staying on the same segment costs the distance travelled backwards.
                let back = (last_along[segment] - place.along).max(0.0);
                let stay = *slot + back * back;
                let before = *slot;
                last_along[segment] = place.along;
                let (from, at) = if stay < best { (stay, segment as u32) } else { (best, best_at) };
                *slot = from + place.offset * place.offset;
                parents[i * segments + segment] = at;
                if before < best {
                    best = before;
                    best_at = segment as u32;
                }
            }
        }
        let mut segment = (0..segments).min_by(|&a, &b| cost[a].total_cmp(&cost[b])).unwrap_or(0);
        let mut result = vec![0.0; stops.len()];
        for i in (0..stops.len()).rev() {
            let (x, y) = stops[i].meters();
            result[i] = self.project_on_segment(segment, x, y).along;
            segment = parents[i * segments + segment] as usize;
        }
        for i in 1..result.len() {
            result[i] = result[i].max(result[i - 1]);
        }
        result
    }
}

/// Part of a shape between two distances, with interpolated ends.
pub fn slice_shape(points: &[Point5], from: f64, to: f64) -> Vec<Point5> {
    let track = Track::new(points);
    let at = |target: f64| -> Option<Point5> {
        let i = track.cumulative.partition_point(|&d| d < target).clamp(1, points.len() - 1);
        let (a, b) = (track.cumulative[i - 1], track.cumulative[i]);
        let t = if b > a { ((target - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 };
        let mix = |p: i32, q: i32| p + (f64::from(q - p) * t).round() as i32;
        Some(Point5 {
            lat: mix(points[i - 1].lat, points[i].lat),
            lon: mix(points[i - 1].lon, points[i].lon),
        })
    };
    if points.len() < 2 || to <= from {
        return Vec::new();
    }
    let mut result = Vec::new();
    result.extend(at(from));
    result.extend(
        points.iter().zip(&track.cumulative).filter(|&(_, &d)| d > from && d < to).map(|(p, _)| *p),
    );
    result.extend(at(to));
    result.dedup();
    result
}

/// Douglas-Peucker with a tolerance in metres.
pub fn simplify(points: &[Point5], tolerance: f64) -> Vec<Point5> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let metric: Vec<_> = points.iter().map(|p| p.meters()).collect();
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0, points.len() - 1)];
    while let Some((start, end)) = stack.pop() {
        let (a, b) = (metric[start], metric[end]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let squared = dx * dx + dy * dy;
        let mut worst = (tolerance, None);
        for (i, p) in metric.iter().enumerate().take(end).skip(start + 1) {
            let t = if squared == 0.0 {
                0.0
            } else {
                (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / squared).clamp(0.0, 1.0)
            };
            let offset = (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy);
            if offset > worst.0 {
                worst = (offset, Some(i));
            }
        }
        if let Some(i) = worst.1 {
            keep[i] = true;
            stack.push((start, i));
            stack.push((i, end));
        }
    }
    points.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

pub fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

pub fn write_signed(out: &mut Vec<u8>, value: i64) {
    write_varint(out, ((value << 1) ^ (value >> 63)) as u64);
}

/// Reads from the front of `input`. `None` on truncated or oversized data.
pub fn read_varint(input: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = input.split_first()?;
        *input = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

pub fn read_signed(input: &mut &[u8]) -> Option<i64> {
    let raw = read_varint(input)?;
    Some((raw >> 1) as i64 ^ -((raw & 1) as i64))
}

pub fn encode_shape(points: &[Point5], out: &mut Vec<u8>) {
    let mut last = Point5::default();
    for p in points {
        write_signed(out, i64::from(p.lat - last.lat));
        write_signed(out, i64::from(p.lon - last.lon));
        last = *p;
    }
}

pub fn decode_shape(mut input: &[u8]) -> Vec<Point5> {
    let mut points = Vec::with_capacity(input.len() / 3);
    let mut last = Point5::default();
    while !input.is_empty() {
        let (Some(lat), Some(lon)) = (read_signed(&mut input), read_signed(&mut input)) else {
            break;
        };
        last = Point5 {
            lat: last.lat.wrapping_add(lat as i32),
            lon: last.lon.wrapping_add(lon as i32),
        };
        points.push(last);
    }
    points
}

/// Google encoded polyline, precision 5.
pub fn encode_polyline(points: &[Point5]) -> String {
    fn push(out: &mut String, delta: i32) {
        let mut value = ((delta << 1) ^ (delta >> 31)) as u32;
        while value >= 0x20 {
            out.push(char::from((0x20 | (value & 0x1f)) as u8 + 63));
            value >>= 5;
        }
        out.push(char::from(value as u8 + 63));
    }
    let mut out = String::with_capacity(points.len() * 5);
    let mut last = Point5::default();
    for p in points {
        push(&mut out, p.lat - last.lat);
        push(&mut out, p.lon - last.lon);
        last = *p;
    }
    out
}

/// West, south, east, north in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BBox(pub [f64; 4]);

impl BBox {
    pub fn new(values: [f64; 4]) -> Option<Self> {
        let [west, south, east, north] = values;
        let valid = values.iter().all(|v| v.is_finite())
            && west <= east
            && south <= north
            && (-180.0..=180.0).contains(&west)
            && (-180.0..=180.0).contains(&east)
            && (-90.0..=90.0).contains(&south)
            && (-90.0..=90.0).contains(&north);
        valid.then_some(Self(values))
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut values = [0.0; 4];
        let mut parts = text.split(',');
        for value in &mut values {
            *value = parts.next()?.trim().parse().ok()?;
        }
        if parts.next().is_some() { None } else { Self::new(values) }
    }

    pub fn contains(&self, lat: f64, lon: f64) -> bool {
        let [west, south, east, north] = self.0;
        lon >= west && lon <= east && lat >= south && lat <= north
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(lat: f64, lon: f64) -> Point5 {
        Point5::from_degrees(lat, lon)
    }

    #[test]
    fn polyline_matches_the_reference_example() {
        let points = [p(38.5, -120.2), p(40.7, -120.95), p(43.252, -126.453)];
        assert_eq!(encode_polyline(&points), "_p~iF~ps|U_ulLnnqC_mqNvxq`@");
    }

    #[test]
    fn shape_round_trip() {
        let points = vec![p(50.5, 4.5), p(50.50001, 4.49999), p(49.0, 5.5)];
        let mut bytes = Vec::new();
        encode_shape(&points, &mut bytes);
        assert_eq!(decode_shape(&bytes), points);
    }

    #[test]
    fn varints_round_trip_and_reject_truncation() {
        let mut bytes = Vec::new();
        for value in [0, -1, 1, 300, i64::MIN, i64::MAX] {
            write_signed(&mut bytes, value);
        }
        let mut input = &bytes[..];
        for value in [0, -1, 1, 300, i64::MIN, i64::MAX] {
            assert_eq!(read_signed(&mut input), Some(value));
        }
        assert_eq!(read_varint(&mut &[0x80u8][..]), None);
    }

    #[test]
    fn distance_is_right_within_one_percent() {
        // Namur station to Liège-Guillemins, about 52.6 km.
        let d = distance(50.4689, 4.8623, 50.6244, 5.5666);
        assert!((d - 52_700.0).abs() < 600.0, "{d}");
    }

    #[test]
    fn simplify_drops_points_on_a_line_only() {
        let points = [p(50.0, 4.0), p(50.001, 4.0), p(50.002, 4.0), p(50.002, 4.01)];
        assert_eq!(simplify(&points, 5.0), vec![points[0], points[2], points[3]]);
    }

    #[test]
    fn projection_window_separates_out_and_back() {
        // East, then back west on the same street.
        let track = Track::new(&[p(50.0, 4.0), p(50.0, 4.02), p(50.0, 4.0)]);
        let half = track.length() / 2.0;
        let point = p(50.0001, 4.005);
        let out = track.project(point, 0.0, half).unwrap();
        let back = track.project(point, half, track.length()).unwrap();
        assert!((out.along - half / 4.0).abs() < 2.0);
        assert!((back.along - (half + half * 0.75)).abs() < 2.0);
        assert!((out.offset - 11.1).abs() < 1.0);
    }

    #[test]
    fn stops_project_in_order_on_a_loop() {
        let shape = [p(50.0, 4.0), p(50.0, 4.02), p(50.0, 4.0)];
        let track = Track::new(&shape);
        // Same place served on the way out and on the way back.
        let along =
            track.project_in_order(&[p(50.0, 4.0), p(50.0, 4.005), p(50.0, 4.02), p(50.0, 4.005)]);
        assert!(along.windows(2).all(|w| w[0] <= w[1]));
        assert!(along[3] > track.length() * 0.8, "{along:?}");
        assert!(along[1] < track.length() * 0.2, "{along:?}");
    }

    #[test]
    fn slicing_interpolates_both_ends() {
        let shape = [p(50.0, 4.0), p(50.0, 4.01), p(50.0, 4.02)];
        let length = Track::new(&shape).length();
        let part = slice_shape(&shape, length * 0.25, length * 0.75);
        assert_eq!(part, vec![p(50.0, 4.005), p(50.0, 4.01), p(50.0, 4.015)]);
    }

    #[test]
    fn bbox_is_validated() {
        assert!(BBox::parse("4.3,50.4,4.6,50.6").unwrap().contains(50.5, 4.4));
        for bad in ["4.6,50.4,4.3,50.6", "1,2,3", "1,2,3,4,5", "NaN,2,3,4", "a,b,c,d", "-200,0,0,0"]
        {
            assert!(BBox::parse(bad).is_none(), "{bad}");
        }
    }
}
