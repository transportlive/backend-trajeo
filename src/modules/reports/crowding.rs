//! Rider reports about crowding: weighted majority of recent votes.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::Serialize;

use crate::core::sync::lock;
use crate::core::time::Day;
use crate::modules::reports::bodies::{self, Body};
use crate::modules::reports::votes::{Support, Vote, cast, tally};

pub const LEVELS: std::ops::RangeInclusive<u8> = 1..=3;
/// Votes older than this are forgotten.
pub const LIFETIME: i64 = 600;
/// Votes keep their full weight for this long, then decay linearly.
const FRESH: i64 = 180;
/// Allowed distance between the reporter and the bus, before the allowance for
/// the distance the bus may have covered since its last position.
const NEAR_METERS: f64 = 200.0;
const NEAR_LIMIT_METERS: f64 = 700.0;
const ESTIMATE_METERS: f64 = 1_000.0;

/// "Full" makes people wait for the next bus, so it needs more than one voice:
/// this weight, from this many independent sources, and no contradiction.
const FULL_WEIGHT: f32 = 1.5;
const FULL_SOURCES: u32 = 2;
pub const FULL: u8 = 3;

pub type TripKey = (String, Day);

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub level: u8,
    /// Independent sources behind this level, not a number of people.
    pub reports: u32,
    pub updated_at: Option<i64>,
    /// Riders disagree.
    pub mixed: bool,
    /// Reported full, without enough independent sources: shown as level 2.
    pub full_to_confirm: bool,
}

fn decay(age: i64) -> f32 {
    if age <= FRESH { 1.0 } else { ((LIFETIME - age) as f32 / (LIFETIME - FRESH) as f32).max(0.0) }
}

/// The answers are the levels; answer 0 is never used.
pub fn summarize(votes: &[Vote], now: i64) -> Summary {
    let levels: [Support; 4] = tally(votes, now, decay);
    // On equal weight the most recent opinion wins.
    let best = (1..=3).filter(|&l| levels[l].sources > 0).max_by(|&a, &b| {
        levels[a].weight.total_cmp(&levels[b].weight).then(levels[a].last.cmp(&levels[b].last))
    });
    let Some(best) = best else { return Summary::default() };
    let support = levels[best];
    let others: f32 = (1..=3).filter(|&l| l != best).map(|l| levels[l].weight).sum();
    let mixed = others * 2.0 >= support.weight;
    let confirmed = support.weight >= FULL_WEIGHT && support.sources >= FULL_SOURCES && !mixed;
    let to_confirm = best as u8 == FULL && !confirmed;
    Summary {
        level: if to_confirm { FULL - 1 } else { best as u8 },
        reports: support.sources,
        updated_at: Some(support.last),
        mixed,
        full_to_confirm: to_confirm,
    }
}

/// Is the reporter close enough? The last bus position is some seconds old, so
/// the limit grows with its age and speed.
pub fn is_near(distance: f64, position_age: i64, speed_kmh: Option<u8>) -> bool {
    let speed = f64::from(speed_kmh.unwrap_or(30).max(20)) / 3.6;
    let allowance = position_age.clamp(0, 60) as f64 * speed;
    distance <= (NEAR_METERS + allowance).min(NEAR_LIMIT_METERS)
}

/// The same for a vehicle whose position is only estimated.
pub fn is_near_estimate(distance: f64) -> bool {
    distance <= ESTIMATE_METERS
}

type Votes = Mutex<HashMap<TripKey, Vec<Vote>>>;

/// What riders say about the vehicles on the road.
#[derive(Default)]
pub struct Board {
    crowding: Votes,
    bodies: Votes,
}

/// Records a vote. A second vote by the same rider replaces the first.
fn add<T>(
    board: &mut HashMap<TripKey, Vec<Vote>>,
    trip: TripKey,
    vote: Vote,
    lifetime: i64,
    summarize: impl Fn(&[Vote], i64) -> T,
) -> T {
    let votes = board.entry(trip).or_default();
    votes.retain(|v| vote.at - v.at < lifetime);
    cast(votes, vote);
    summarize(votes, vote.at)
}

/// Drops expired votes, and those from the "future" after a replay loop.
fn purge(votes: &Votes, now: i64, lifetime: i64) {
    lock(votes).retain(|_, votes| {
        votes.retain(|v| (-LIFETIME..lifetime).contains(&(now - v.at)));
        !votes.is_empty()
    });
}

impl Board {
    /// The summary, and whether this is a new voice for the statistics: one for
    /// each account, or network of strangers, and trip, and only from someone
    /// near the vehicle.
    pub fn vote(&self, trip: TripKey, mut vote: Vote) -> (Summary, bool) {
        // Held to the end: two votes at once cannot both be new.
        let mut board = lock(&self.crowding);
        let mut known = false;
        for v in board.get(&trip).into_iter().flatten().filter(|v| v.checked) {
            let is_stranger = !v.established && !vote.established;
            known |= v.voter == vote.voter || is_stranger && v.network == vote.network;
        }
        let is_new = vote.checked && !known;
        // Remembered when the same rider votes again without a position.
        vote.checked |= known;
        (add(&mut board, trip, vote, LIFETIME, summarize), is_new)
    }

    pub fn summary(&self, trip: &TripKey, now: i64) -> Summary {
        lock(&self.crowding).get(trip).map_or_else(Summary::default, |v| summarize(v, now))
    }

    pub fn vote_body(&self, trip: TripKey, vote: Vote) -> Body {
        add(&mut lock(&self.bodies), trip, vote, bodies::LIFETIME, bodies::summarize)
    }

    pub fn body(&self, trip: &TripKey, now: i64) -> Body {
        lock(&self.bodies).get(trip).map_or_else(Body::default, |v| bodies::summarize(v, now))
    }

    pub fn purge(&self, now: i64) {
        purge(&self.crowding, now, LIFETIME);
        purge(&self.bodies, now, bodies::LIFETIME);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::reports::votes::STRANGER;

    /// An established account.
    fn vote(voter: u8, level: usize, at: i64, weight: f32) -> Vote {
        Vote {
            voter: [voter; 16],
            network: [voter; 16],
            established: true,
            checked: true,
            answer: level,
            at,
            weight,
        }
    }

    fn stranger(voter: u8, network: u8, level: usize) -> Vote {
        Vote { network: [network; 16], established: false, ..vote(voter, level, 0, STRANGER) }
    }

    #[test]
    fn majority_wins_and_disagreement_shows() {
        let votes = [vote(1, 1, 0, 1.0), vote(2, 1, 10, 1.0), vote(3, 3, 20, 1.0)];
        let summary = summarize(&votes, 30);
        assert_eq!((summary.level, summary.reports, summary.updated_at), (1, 2, Some(10)));
        assert!(summary.mixed);
        assert!(!summarize(&votes[..2], 30).mixed);
    }

    #[test]
    fn full_needs_independent_sources() {
        let level = |votes: &[Vote]| {
            let summary = summarize(votes, 0);
            (summary.level, summary.full_to_confirm)
        };
        assert_eq!(level(&[vote(1, 3, 0, 1.0)]), (2, true), "a single account");
        assert_eq!(level(&[vote(1, 3, 0, 1.0), vote(2, 3, 0, 1.0)]), (3, false));
        assert_eq!(level(&[vote(1, 3, 0, 1.0), stranger(2, 2, 3)]), (3, false));
        let crowd: Vec<Vote> = (0..8).map(|i| stranger(i, 1, 3)).collect();
        assert_eq!(level(&crowd), (2, true), "one network, however many devices");
        assert_eq!(level(&[stranger(1, 1, 3), stranger(2, 2, 3)]), (2, true));
        let three = [stranger(1, 1, 3), stranger(2, 2, 3), stranger(3, 3, 3)];
        assert_eq!(level(&three), (3, false), "three networks");
        let disputed = [vote(1, 3, 0, 1.0), vote(2, 3, 0, 1.0), vote(3, 1, 0, 1.0)];
        assert_eq!(level(&disputed), (2, true));
        assert_eq!(level(&[stranger(1, 1, 1)]), (1, false), "other levels need nothing more");
    }

    #[test]
    fn old_votes_weigh_less_then_disappear() {
        let votes = [vote(1, 2, 0, 1.0), vote(2, 1, 500, 1.0)];
        assert_eq!(summarize(&votes, 510).level, 1);
        assert_eq!(summarize(&votes[..1], LIFETIME), Summary::default());
    }

    #[test]
    fn unverified_votes_do_not_beat_a_verified_one() {
        let votes = [vote(1, 3, 10, 0.4), vote(2, 1, 0, 1.0)];
        assert_eq!(summarize(&votes, 20).level, 1);
    }

    #[test]
    fn one_vote_per_rider_and_trip() {
        let board = Board::default();
        let trip = ("7-A".to_owned(), 1);
        board.vote(trip.clone(), vote(1, 3, 0, 1.0));
        assert!(!board.vote(trip.clone(), vote(1, 3, 1, 1.0)).1, "the same voice");
        let (summary, _) = board.vote(trip.clone(), vote(1, 1, 5, 1.0));
        assert_eq!((summary.level, summary.reports, summary.mixed), (1, 1, false));
        board.purge(5 + LIFETIME);
        assert_eq!(board.summary(&trip, 5), Summary::default());
    }

    #[test]
    fn proximity_allows_for_the_age_of_the_position() {
        assert!(is_near(190.0, 0, Some(0)));
        assert!(!is_near(300.0, 0, Some(50)));
        assert!(is_near(300.0, 15, Some(50)));
        assert!(!is_near(900.0, 600, Some(100)));
    }

    #[test]
    fn simultaneous_votes_of_one_rider_are_one_voice() {
        let board = Board::default();
        for trip in 0..300 {
            let gate = std::sync::Barrier::new(4);
            let count = &|| {
                gate.wait();
                board.vote((format!("tec:{trip}"), 1), vote(1, 1, 0, 1.0)).1
            };
            let new = std::thread::scope(|scope| {
                let votes: Vec<_> = (0..4).map(|_| scope.spawn(count)).collect();
                votes.into_iter().map(|v| v.join().unwrap()).filter(|n| *n).count()
            });
            assert_eq!(new, 1);
        }
    }
}
