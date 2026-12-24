//! Makes one line of what several trips drove.
//!
//! The positions of a trip are 100 to 400 m apart, so a single one cuts the
//! corners. Those of the others fall in between: each point goes where it
//! lengthens the line the least, and points of the same place become one.

use super::geometry::{gap, to_line};
use crate::core::geo::{Point5, simplify};

/// Points this close are the same place, seen several times.
const SAME_PLACE: f64 = 25.0;
const SIMPLIFY_METERS: f64 = 10.0;
/// A point that adds more than this, and that no other trip comes near, is left
/// out: a stop at a depot, or a jump of the receiver.
const LONELY_DETOUR: f64 = 120.0;
const MAX_NODES: usize = 200;

#[derive(Clone, Copy)]
struct Node {
    lat: f64,
    lon: f64,
    weight: f64,
}

impl Node {
    fn new(p: Point5) -> Self {
        Self { lat: f64::from(p.lat), lon: f64::from(p.lon), weight: 1.0 }
    }

    fn point(self) -> Point5 {
        Point5 { lat: self.lat.round() as i32, lon: self.lon.round() as i32 }
    }

    fn add(&mut self, p: Point5) {
        let total = self.weight + 1.0;
        self.lat += (f64::from(p.lat) - self.lat) / total;
        self.lon += (f64::from(p.lon) - self.lon) / total;
        self.weight = total;
    }
}

/// What `p` adds to the way from `a` to `b`.
fn cost(a: Point5, p: Point5, b: Point5) -> f64 {
    gap(a, p) + gap(p, b) - gap(a, b)
}

/// Puts the points of a trip in the line, in the order in which they were driven.
fn insert(line: &mut Vec<Node>, run: &[Point5]) {
    let mut from = 0;
    for &p in run {
        let inside = from.max(1)..line.len() - 1;
        let near = inside.filter(|&i| gap(line[i].point(), p) <= SAME_PLACE);
        let closest =
            near.min_by(|&a, &b| gap(line[a].point(), p).total_cmp(&gap(line[b].point(), p)));
        if let Some(i) = closest {
            line[i].add(p);
            from = i;
            continue;
        }
        let place = |i: &usize| cost(line[*i].point(), p, line[*i + 1].point());
        let best = (from..line.len() - 1).min_by(|a, b| place(a).total_cmp(&place(b)));
        if let Some(i) = best.filter(|_| line.len() < MAX_NODES) {
            line.insert(i + 1, Node::new(p));
            from = i + 1;
        }
    }
}

/// `runs`: the points of each trip away from the planned line, which it left at
/// `start` and joined again at `end`.
pub fn merge(runs: &[&[Point5]], start: Point5, end: Point5) -> Vec<Point5> {
    let mut order: Vec<&[Point5]> = runs.iter().filter(|r| !r.is_empty()).copied().collect();
    order.sort_by_key(|run| std::cmp::Reverse(run.len()));
    let mut line = vec![Node::new(start), Node::new(end)];
    for run in &order {
        insert(&mut line, run);
    }
    let mut points: Vec<Point5> = line.iter().map(|n| n.point()).collect();
    if order.len() > 2 {
        drop_lonely(&mut points, &order);
    }
    points.dedup();
    simplify(&points, SIMPLIFY_METERS)
}

fn drop_lonely(points: &mut Vec<Point5>, runs: &[&[Point5]]) {
    let mut i = 1;
    while i + 1 < points.len() {
        let p = points[i];
        let near = runs.iter().filter(|run| to_line(p, run).0 <= 2.0 * SAME_PLACE).count();
        if near < 2 && cost(points[i - 1], p, points[i + 1]) > LONELY_DETOUR {
            points.remove(i);
        } else {
            i += 1;
        }
    }
}

/// Do these points follow this line? Between two of its points far apart the
/// line is a chord, and the road may be up to half of it away.
pub fn follows(points: &[Point5], line: &[Point5]) -> bool {
    let is_near = |p: &&Point5| {
        line.windows(2).any(|pair| {
            let (offset, chord) = to_line(**p, pair);
            offset <= (40.0 + 0.45 * chord).min(300.0)
        })
    };
    !points.is_empty() && points.iter().filter(is_near).count() * 5 >= points.len() * 4
}

#[cfg(test)]
mod tests {
    use super::super::geometry::length;
    use super::*;

    fn p(north: i32, east: i32) -> Point5 {
        // 1.11 m for each unit, both ways.
        Point5 { lat: 5_000_000 + north, lon: 400_000 + east * 100 / 64 }
    }

    #[test]
    fn several_trips_give_back_the_corners() {
        // North 300 m, east 400 m, south 300 m; each trip sees three points of it.
        let runs = [
            vec![p(150, 0), p(300, 150), p(250, 400)],
            vec![p(250, 0), p(300, 300), p(100, 400)],
            vec![p(50, 0), p(300, 20), p(298, 380)],
        ];
        let runs: Vec<&[Point5]> = runs.iter().map(Vec::as_slice).collect();
        let line = merge(&runs, p(0, 0), p(0, 400));
        assert!((length(&line) - 1_112.0).abs() < 50.0, "{} m: {line:?}", length(&line));
        assert!(line.len() <= 7, "{line:?}");
        let one = merge(&runs[..1], p(0, 0), p(0, 400));
        assert!(length(&one) < length(&line), "one trip cuts the corners");
    }

    #[test]
    fn a_jump_of_one_trip_is_left_out() {
        let straight =
            |offset: i32| -> Vec<Point5> { (0..5).map(|i| p(300, i * 100 + offset)).collect() };
        let mut wild = straight(30);
        wild.insert(2, p(900, 200));
        let runs = [straight(0), straight(50), wild];
        let runs: Vec<&[Point5]> = runs.iter().map(Vec::as_slice).collect();
        let line = merge(&runs, p(300, -50), p(300, 500));
        assert!(line.iter().all(|q| q.lat < 5_000_400), "{line:?}");
    }

    #[test]
    fn a_parallel_street_is_another_way() {
        let line: Vec<Point5> = (0..10).map(|i| p(0, i * 60)).collect();
        assert!(follows(&[p(10, 100), p(-15, 300)], &line));
        assert!(!follows(&[p(120, 100), p(120, 300)], &line));
        assert!(!follows(&[], &line));
        assert!(follows(&[p(90, 200)], &[p(0, 0), p(0, 250), p(0, 260)]), "a corner cut");
    }
}
