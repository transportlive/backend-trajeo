//! Rider reports about the body of a bus. The operator's feeds never tell it.

use serde::Serialize;

use crate::modules::reports::votes::{Support, Vote, tally};

/// A bus keeps its body for the whole trip: votes last as long as a trip can.
pub const LIFETIME: i64 = 4 * 3_600;

/// Answer 0 is "unknown": what is shown without votes, never a vote.
const NAMES: [&str; 4] = ["unknown", "standard", "articulated", "midi"];

/// Number of a body that riders can report.
pub fn parse(name: &str) -> Option<u8> {
    NAMES.iter().skip(1).position(|n| *n == name).map(|i| i as u8 + 1)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Body {
    /// Position in `NAMES`; bits 2 and 3 of the flags of a live frame.
    pub value: u8,
    /// Independent sources behind this value.
    pub reports: u32,
}

#[derive(Serialize)]
pub struct BodyView {
    value: &'static str,
    reports: u32,
}

impl Body {
    pub fn view(self) -> BodyView {
        BodyView { value: NAMES[usize::from(self.value) % NAMES.len()], reports: self.reports }
    }
}

/// A single rider without a position does not decide alone; one who is near the
/// bus does.
const MINIMUM_WEIGHT: f32 = 0.6;

/// The body most riders give. Unknown while they disagree, or while nobody is
/// known to be there: a neutral drawing is better than a wrong one.
pub fn summarize(votes: &[Vote], now: i64) -> Body {
    let answers: [Support; 4] = tally(votes, now, |age| f32::from(u8::from(age < LIFETIME)));
    let Some(best) = (1..4).max_by(|&a, &b| answers[a].weight.total_cmp(&answers[b].weight)) else {
        return Body::default();
    };
    let support = answers[best];
    let others: f32 = (1..4).filter(|&i| i != best).map(|i| answers[i].weight).sum();
    if support.weight < MINIMUM_WEIGHT - 0.001 || others * 2.0 >= support.weight {
        return Body::default();
    }
    Body { value: best as u8, reports: support.sources }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vote(voter: u8, answer: usize, at: i64) -> Vote {
        Vote {
            voter: [voter; 16],
            network: [voter; 16],
            established: true,
            checked: true,
            answer,
            at,
            weight: 1.0,
        }
    }

    #[test]
    fn names_are_those_of_the_contract() {
        assert_eq!(["standard", "articulated", "midi"].map(parse), [Some(1), Some(2), Some(3)]);
        assert!(parse("unknown").is_none() && parse("double").is_none());
    }

    #[test]
    fn the_majority_wins_and_a_dispute_is_unknown() {
        let votes = [vote(1, 2, 0), vote(2, 2, 10), vote(3, 2, 20), vote(4, 1, 30)];
        assert_eq!(summarize(&votes, 40), Body { value: 2, reports: 3 });
        assert_eq!(summarize(&votes[2..], 40), Body::default(), "one against one");
        assert_eq!(summarize(&[], 0), Body::default());
        assert_eq!(summarize(&votes[..1], LIFETIME - 1).value, 2, "for the whole trip");
        assert_eq!(summarize(&votes[..1], LIFETIME), Body::default());
    }
}
