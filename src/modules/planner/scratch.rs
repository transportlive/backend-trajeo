//! What a search writes down, kept from one search to the next.

use crate::timetable::model::NONE;

/// Rides at most, so four changes.
pub(super) const MAX_ROUNDS: usize = 5;
pub(super) const UNREACHED: i32 = i32::MAX;

#[derive(Clone, Copy)]
pub(super) struct Label {
    /// Time from which one can board here after this round: walk and margin
    /// included.
    pub(super) time: i32,
    /// Best time when stepping off a vehicle in this round.
    pub(super) ride_time: i32,
    pub(super) trip: u32,
    /// Stop reached by bus from which one walks here, or `NONE`.
    pub(super) walk_from: u32,
    pub(super) board: u16,
    pub(super) alight: u16,
    pub(super) day: u8,
}

pub(super) const EMPTY: Label = Label {
    time: UNREACHED,
    ride_time: UNREACHED,
    trip: NONE,
    walk_from: NONE,
    board: 0,
    alight: 0,
    day: 0,
};

/// Buffers reused between searches.
pub struct Scratch {
    pub(super) rounds: Vec<Vec<Label>>,
    pub(super) touched: Vec<Vec<u32>>,
    /// Best time to board at each stop, by any means.
    pub(super) best: Vec<i32>,
    /// Best time when stepping off a bus. Kept apart: only these arrivals may be
    /// followed by a walk, even where one can walk to the stop sooner.
    pub(super) best_ride: Vec<i32>,
    pub(super) egress: Vec<i32>,
    pub(super) egress_stops: Vec<u32>,
    pub(super) marked: Vec<u32>,
    pub(super) is_marked: Vec<bool>,
    pub(super) queue: Vec<u32>,
    pub(super) queued: Vec<u32>,
}

impl Scratch {
    pub fn new(stops: usize, patterns: usize) -> Self {
        Self {
            rounds: vec![vec![EMPTY; stops]; MAX_ROUNDS + 1],
            touched: vec![Vec::new(); MAX_ROUNDS + 1],
            best: vec![UNREACHED; stops],
            best_ride: vec![UNREACHED; stops],
            egress: vec![UNREACHED; stops],
            egress_stops: Vec::new(),
            marked: Vec::new(),
            is_marked: vec![false; stops],
            queue: Vec::new(),
            queued: vec![NONE; patterns],
        }
    }

    pub fn fits(&self, stops: usize, patterns: usize) -> bool {
        self.best.len() == stops && self.queued.len() == patterns
    }

    pub(super) fn reset(&mut self) {
        for (labels, touched) in self.rounds.iter_mut().zip(&mut self.touched) {
            for stop in touched.drain(..) {
                labels[stop as usize] = EMPTY;
                self.best[stop as usize] = UNREACHED;
                self.best_ride[stop as usize] = UNREACHED;
            }
        }
        for stop in self.egress_stops.drain(..) {
            self.egress[stop as usize] = UNREACHED;
        }
        for stop in self.marked.drain(..) {
            self.is_marked[stop as usize] = false;
        }
    }
}
