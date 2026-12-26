//! The tracks as a graph. A node is a place on one track; a train is there in one
//! of the two directions of the track.

use std::collections::{BTreeMap, HashMap};

use super::Tracks;
use crate::core::geo::{Point5, Track};

/// How far the point of a station may be from one of its tracks.
const STATION_METERS: f64 = 150.0;
/// The switches are not in the data: near the end of a track, a train may go to
/// any other one this close that runs the same way.
const SWITCH_METERS: f64 = 30.0;
/// Two ends this close are one place.
const JOINED_METERS: f64 = 3.0;
/// Side of a cell of the index, in degrees x 1e5: at least 350 m.
const CELL: i32 = 500;
/// Largest angle between two tracks that join, in degrees.
const MAX_TURN: i32 = 60;

pub(super) struct Node {
    pub(super) track: u32,
    /// Metres from the start of the track.
    pub(super) along: f64,
    pub(super) point: Point5,
    bearing: i32,
}

/// Way to another track.
pub(super) struct Link {
    pub(super) to: u32,
    pub(super) cost: f64,
    /// The other track is drawn in the opposite direction.
    pub(super) flips: bool,
}

pub struct Rails {
    lines: Tracks,
    tracks: Vec<Track>,
    cells: HashMap<(i32, i32), Vec<(u32, u32)>>,
    pub(super) nodes: Vec<Node>,
    pub(super) links: Vec<Vec<Link>>,
    /// Neighbours on the same track: backwards, forwards.
    pub(super) beside: Vec<[Option<u32>; 2]>,
    /// Ends that lead nowhere: a border or a buffer.
    pub(super) loose_ends: Vec<u32>,
    /// Nodes of each station, with their distance from it.
    stations: HashMap<(i32, i32), Vec<(u32, f64)>>,
}

fn cell(point: Point5) -> (i32, i32) {
    (point.lat.div_euclid(CELL), point.lon.div_euclid(CELL))
}

impl Rails {
    /// `stations`: every place where a train may stop.
    pub fn new(lines: Tracks, stations: impl Iterator<Item = Point5>) -> Self {
        let tracks: Vec<Track> = lines.iter().map(|line| Track::new(line)).collect();
        let mut cells: HashMap<_, Vec<_>> = HashMap::new();
        for (track, line) in lines.iter().enumerate() {
            for (segment, ends) in line.windows(2).enumerate() {
                let (a, b) = (cell(ends[0]), cell(ends[1]));
                for lat in a.0.min(b.0)..=a.0.max(b.0) {
                    for lon in a.1.min(b.1)..=a.1.max(b.1) {
                        cells.entry((lat, lon)).or_default().push((track as u32, segment as u32));
                    }
                }
            }
        }
        let mut rails = Self {
            lines,
            tracks,
            cells,
            nodes: Vec::new(),
            links: Vec::new(),
            beside: Vec::new(),
            loose_ends: Vec::new(),
            stations: HashMap::new(),
        };
        rails.join_ends();
        for station in stations {
            if !rails.stations.contains_key(&(station.lat, station.lon)) {
                let near = rails.near(station, STATION_METERS);
                let nodes = near.iter().map(|&(t, along, far)| (rails.node(t, along), far));
                let nodes = nodes.collect();
                rails.stations.insert((station.lat, station.lon), nodes);
            }
        }
        rails.order();
        rails
    }

    /// Nearest place of each track around a point: track, metres along, distance.
    fn near(&self, point: Point5, radius: f64) -> Vec<(u32, f64, f64)> {
        let (lat, lon) = cell(point);
        let mut found: BTreeMap<u32, (f64, f64)> = BTreeMap::new();
        for at in (lat - 1..=lat + 1).flat_map(|a| (lon - 1..=lon + 1).map(move |b| (a, b))) {
            for &(track, segment) in self.cells.get(&at).into_iter().flatten() {
                let place = self.tracks[track as usize].project_on(segment as usize, point);
                let best = found.entry(track).or_insert((0.0, f64::INFINITY));
                if place.offset < best.1 {
                    *best = (place.along, place.offset);
                }
            }
        }
        let near = found.into_iter().filter(|(_, (_, offset))| *offset <= radius);
        near.map(|(track, (along, offset))| (track, along, offset)).collect()
    }

    fn node(&mut self, track: u32, along: f64) -> u32 {
        let (point, bearing) = self.tracks[track as usize].at(along).unwrap_or_default();
        self.nodes.push(Node { track, along, point, bearing: i32::from(bearing) });
        self.links.push(Vec::new());
        self.nodes.len() as u32 - 1
    }

    fn join_ends(&mut self) {
        for track in 0..self.lines.len() as u32 {
            for along in [0.0, self.tracks[track as usize].length()] {
                let end = self.node(track, along);
                let mut is_joined = false;
                for (other, at, far) in self.near(self.nodes[end as usize].point, SWITCH_METERS) {
                    if other == track {
                        continue;
                    }
                    let there = self.node(other, at);
                    let bearing = |node: u32| self.nodes[node as usize].bearing;
                    let turn = (bearing(end) - bearing(there)).rem_euclid(360);
                    let turn = turn.min(360 - turn);
                    if turn > MAX_TURN && turn < 180 - MAX_TURN {
                        continue;
                    }
                    let cost = if far <= JOINED_METERS { far } else { 20.0 + 3.0 * far };
                    let flips = turn > 90;
                    is_joined |= far <= JOINED_METERS;
                    self.links[end as usize].push(Link { to: there, cost, flips });
                    self.links[there as usize].push(Link { to: end, cost, flips });
                }
                if !is_joined {
                    self.loose_ends.push(end);
                }
            }
        }
    }

    fn order(&mut self) {
        let mut order: Vec<u32> = (0..self.nodes.len() as u32).collect();
        let key = |i: u32| (self.nodes[i as usize].track, self.nodes[i as usize].along);
        order.sort_by(|&a, &b| {
            let (a, b) = (key(a), key(b));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        self.beside = vec![[None; 2]; self.nodes.len()];
        for pair in order.windows(2) {
            let (a, b) = (pair[0] as usize, pair[1] as usize);
            if self.nodes[a].track == self.nodes[b].track {
                self.beside[a][1] = Some(pair[1]);
                self.beside[b][0] = Some(pair[0]);
            }
        }
    }

    /// Where a train looks, in degrees.
    pub(super) fn heading(&self, state: u32) -> i32 {
        self.nodes[(state / 2) as usize].bearing + if state % 2 == 1 { 0 } else { 180 }
    }

    /// Empty away from the tracks: abroad.
    pub(super) fn station(&self, point: Point5) -> &[(u32, f64)] {
        self.stations.get(&(point.lat, point.lon)).map_or(&[], Vec::as_slice)
    }

    /// The rails between two places of a track, in the direction of the train.
    pub(super) fn piece(&self, track: u32, from: f64, to: f64) -> Vec<Point5> {
        let line = &self.lines[track as usize];
        let mut points = crate::core::geo::slice_shape(line, from.min(to), from.max(to));
        if from > to {
            points.reverse();
        }
        points
    }
}
