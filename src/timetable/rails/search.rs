//! The way of a train: the shortest one on the rails through all its stations.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use super::graph::Rails;
use crate::core::geo::{Point5, simplify};

/// Costs, in metres. A train turns round in a station, hardly ever elsewhere.
const TURN_IN_STATION: f64 = 300.0;
const TURN_ELSEWHERE: f64 = 5_000.0;
/// Going to another platform, for each metre between the two.
const CHANGE_PLATFORM: f64 = 3.0;
/// For each metre between the point of a station and the track where a train stops.
const BESIDE_STATION: f64 = 5.0;
/// A metre without rails, beyond the border: rails are followed as far as possible.
const WITHOUT_RAILS: f64 = 1.5;
/// The search goes on this far after the first place found in a station, as the
/// other tracks may suit the rest of the way better.
const LEEWAY: f64 = 1_500.0;
/// A longer way than this, compared with a straight line, is no way.
const LONGEST: (f64, f64) = (3.0, 5_000.0);
/// The same towards a stop without rails.
const LONGEST_ABROAD: (f64, f64) = (WITHOUT_RAILS, 1_000.0);
const SIMPLIFY_METERS: f64 = 3.0;

/// A node and a direction: twice the node, plus one towards the end of its track.
type State = u32;

/// What it costs to be there, and the state before.
type Costs = HashMap<State, (f64, Option<State>)>;

/// The states in which a train may be at a stop, with the cost of the place.
struct Halt {
    stop: Point5,
    states: Vec<(State, f64)>,
    is_loose: bool,
}

struct Leg {
    /// Where each state of the departure comes from in the arrival before.
    boarding: HashMap<State, State>,
    costs: Costs,
}

impl Rails {
    /// The line of a train through its stops. `None` when no part of it is on known
    /// rails.
    pub fn way(&self, stops: &[Point5]) -> Option<Vec<Point5>> {
        let mut line = Vec::new();
        let mut is_on_rails = false;
        let mut start = 0;
        while start + 1 < stops.len() {
            if let Some((count, part)) = self.run(&stops[start..]) {
                line.extend(part);
                start += count;
                is_on_rails = true;
            } else {
                line.extend(&stops[start..start + 2]);
                start += 1;
            }
        }
        line.dedup();
        is_on_rails.then(|| simplify(&line, SIMPLIFY_METERS))
    }

    fn halt(&self, stop: Point5) -> Halt {
        let both = |node: u32, cost: f64| [(2 * node, cost), (2 * node + 1, cost)];
        let near = self.station(stop);
        let is_loose = near.is_empty();
        let states = if is_loose {
            let far = |end: u32| WITHOUT_RAILS * stop.away_from(self.nodes[end as usize].point);
            self.loose_ends.iter().flat_map(|&end| both(end, far(end))).collect()
        } else {
            near.iter().flat_map(|&(node, far)| both(node, BESIDE_STATION * far)).collect()
        };
        Halt { stop, states, is_loose }
    }

    /// Follows the rails from the first stop as far as they go, at most to a stop
    /// beyond them. Returns how many stops further that is.
    fn run(&self, stops: &[Point5]) -> Option<(usize, Vec<Point5>)> {
        let mut from = self.halt(stops[0]);
        let starts_loose = from.is_loose;
        let mut departures: Vec<(State, f64)> = from.states.clone();
        let mut boarding = HashMap::new();
        let mut legs: Vec<Leg> = Vec::new();
        let mut arrivals: Vec<(State, f64)> = Vec::new();
        for pair in stops.windows(2) {
            let to = self.halt(pair[1]);
            if from.is_loose && to.is_loose {
                break;
            }
            let (costs, reached) = self.leg((&from, &departures), &to);
            if reached.is_empty() {
                break;
            }
            legs.push(Leg { boarding: std::mem::take(&mut boarding), costs });
            arrivals = reached;
            from = to;
            if from.is_loose {
                break;
            }
            (departures, boarding) = self.change(&from, &arrivals);
        }
        let last = arrivals.iter().min_by(|a, b| a.1.total_cmp(&b.1))?.0;
        let mut line = self.drawn(&legs, last);
        if starts_loose {
            line.insert(0, stops[0]);
        }
        if from.is_loose {
            line.push(stops[legs.len()]);
        }
        Some((legs.len(), line))
    }

    /// Cost of leaving a station from each of its tracks, whichever the arrival.
    fn change(
        &self,
        station: &Halt,
        arrivals: &[(State, f64)],
    ) -> (Vec<(State, f64)>, HashMap<State, State>) {
        let mut boarding = HashMap::new();
        let mut departures = Vec::new();
        for &(state, _) in &station.states {
            let cost = |&(before, cost): &(State, f64)| {
                let turns = self.is_turned(before, state);
                let turn = if turns { TURN_IN_STATION } else { 0.0 };
                (
                    before,
                    cost + CHANGE_PLATFORM * self.point(before).away_from(self.point(state)) + turn,
                )
            };
            let best = arrivals.iter().map(cost).min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((before, cost)) = best {
                boarding.insert(state, before);
                departures.push((state, cost));
            }
        }
        (departures, boarding)
    }

    fn point(&self, state: State) -> Point5 {
        self.nodes[(state / 2) as usize].point
    }

    /// Do two states of a station go in opposite directions?
    fn is_turned(&self, a: State, b: State) -> bool {
        let turn = (self.heading(a) - self.heading(b)).rem_euclid(360);
        (90..270).contains(&turn)
    }

    /// Shortest ways from the departures to the states of a halt. Returns the costs
    /// of all the places seen, and those of the halt.
    fn leg(
        &self,
        (start, from): (&Halt, &[(State, f64)]),
        to: &Halt,
    ) -> (Costs, Vec<(State, f64)>) {
        let targets: HashMap<State, f64> = to.states.iter().copied().collect();
        let least = from.iter().map(|d| d.1).fold(f64::INFINITY, f64::min);
        let (base, longest) = match (start.is_loose, to.is_loose) {
            (true, _) => (0.0, LONGEST_ABROAD),
            (_, true) => (least, LONGEST_ABROAD),
            _ => (least, LONGEST),
        };
        let mut limit = base + longest.0 * start.stop.away_from(to.stop) + longest.1;
        let mut costs = Costs::new();
        let mut queue = BinaryHeap::new();
        // The cost of a way through this place, at the very least: what leads away
        // from the stop comes last. In millimetres, as a heap needs an order.
        let total = |cost: f64, state: State| cost + self.point(state).away_from(to.stop);
        let rank = |cost: f64, state: State| (total(cost, state) * 1e3) as u64;
        let key = |cost: f64, state: State| Reverse((rank(cost, state), state));
        for &(state, cost) in from {
            costs.insert(state, (cost, None));
            queue.push(key(cost, state));
        }
        let mut reached = Vec::new();
        while let Some(Reverse((known, state))) = queue.pop() {
            let Some(&(cost, _)) = costs.get(&state) else { continue };
            if rank(cost, state) != known {
                continue;
            }
            if total(cost, state) > limit {
                break;
            }
            if let Some(more) = targets.get(&state) {
                if cost + more <= limit {
                    reached.push((state, cost + more));
                }
                limit = limit.min(cost + more + LEEWAY);
            }
            self.each_next(state, |next, more| {
                let cost = cost + more;
                if total(cost, next) <= limit && costs.get(&next).is_none_or(|known| cost < known.0)
                {
                    costs.insert(next, (cost, Some(state)));
                    queue.push(key(cost, next));
                }
            });
        }
        (costs, reached)
    }

    fn each_next(&self, state: State, mut visit: impl FnMut(State, f64)) {
        let (node, way) = ((state / 2) as usize, state % 2);
        if let Some(next) = self.beside[node][way as usize] {
            let far = (self.nodes[next as usize].along - self.nodes[node].along).abs();
            visit(2 * next + way, far);
        }
        for link in &self.links[node] {
            visit(2 * link.to + (way ^ u32::from(link.flips)), link.cost);
        }
        visit(state ^ 1, TURN_ELSEWHERE);
    }

    /// The rails under the states that lead to the last one.
    fn drawn(&self, legs: &[Leg], last: State) -> Vec<Point5> {
        let mut nodes = Vec::new();
        let mut state = last;
        for leg in legs.iter().rev() {
            nodes.push(state / 2);
            while let Some(&(_, Some(before))) = leg.costs.get(&state) {
                nodes.push(before / 2);
                state = before;
            }
            state = leg.boarding.get(&state).copied().unwrap_or(state);
        }
        nodes.reverse();
        let place = |node: u32| &self.nodes[node as usize];
        let mut line = Vec::new();
        for pair in nodes.windows(2) {
            let (a, b) = (place(pair[0]), place(pair[1]));
            if a.track == b.track {
                line.extend(self.piece(a.track, a.along, b.along));
            } else {
                line.extend([a.point, b.point]);
            }
        }
        line.dedup();
        line
    }
}
