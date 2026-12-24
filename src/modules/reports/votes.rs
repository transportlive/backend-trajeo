//! Weighing what strangers say about a vehicle. Used for crowding; made for any
//! question with a few possible answers.
//!
//! An established account speaks for itself. Everyone else counts through the
//! network they write from: device ids and new accounts are free, so all of
//! them behind one address share the weight of a single voice.

pub type Voter = [u8; 16];

/// Accounts younger than this count like riders without an account.
pub const ESTABLISHED_SECONDS: i64 = 7 * 86_400;
/// Weight of a rider without an established account.
pub const STRANGER: f32 = 0.6;
/// Weight that all strangers together can reach for one answer.
pub const STRANGERS_LIMIT: f32 = 1.8;
/// Votes of strangers kept for one network and vehicle.
const PER_NETWORK: usize = 8;
/// Votes kept for one vehicle.
const PER_SUBJECT: usize = 200;

#[derive(Clone, Copy, Debug)]
pub struct Vote {
    /// Opaque: an account or a device, keyed for one trip.
    pub voter: Voter,
    /// Opaque: the network, keyed for one trip.
    pub network: Voter,
    /// Cast from an established account.
    pub established: bool,
    /// Cast by someone known to be near the vehicle.
    pub checked: bool,
    /// Position in the list of answers.
    pub answer: usize,
    pub at: i64,
    /// 0 to 1: reliability of the voter, lower without a position check.
    pub weight: f32,
}

/// What speaks for one answer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Support {
    pub weight: f32,
    /// Independent voices: established accounts, and networks of strangers.
    pub sources: u32,
    pub last: i64,
}

/// Records a vote; a second one by the same voter replaces the first. Memory
/// stays bounded, and strangers never push out an established account.
pub fn cast(votes: &mut Vec<Vote>, vote: Vote) {
    votes.retain(|v| v.voter != vote.voter);
    if !vote.established {
        let same = |v: &Vote| !v.established && v.network == vote.network;
        if votes.iter().filter(|v| same(v)).count() >= PER_NETWORK {
            remove_oldest(votes, same);
        }
    }
    if votes.len() >= PER_SUBJECT && !remove_oldest(votes, |v| !v.established) {
        remove_oldest(votes, |_| true);
    }
    votes.push(vote);
}

fn remove_oldest(votes: &mut Vec<Vote>, among: impl Fn(&Vote) -> bool) -> bool {
    let found = votes.iter().enumerate().filter(|(_, v)| among(v)).min_by_key(|(_, v)| v.at);
    let Some((index, _)) = found else { return false };
    votes.remove(index);
    true
}

/// Support of each answer. `decay` gives the share of its weight that a vote of
/// some age keeps.
pub fn tally<const N: usize>(votes: &[Vote], now: i64, decay: impl Fn(i64) -> f32) -> [Support; N] {
    let mut known = [Support::default(); N];
    let mut strangers = [Support::default(); N];
    let weight = |vote: &Vote| vote.weight * decay((now - vote.at).max(0));
    let valid = |vote: &&Vote| vote.answer < N && weight(vote) > 0.0;
    let mut networks: Vec<Voter> = Vec::new();
    for vote in votes.iter().filter(valid) {
        if vote.established {
            let slot = &mut known[vote.answer];
            slot.weight += weight(vote);
            slot.sources += 1;
            slot.last = slot.last.max(vote.at);
            continue;
        }
        if networks.contains(&vote.network) {
            continue;
        }
        networks.push(vote.network);
        // One voice for the network, shared between its answers.
        let group =
            || votes.iter().filter(valid).filter(|v| !v.established && v.network == vote.network);
        let total: f32 = group().map(weight).sum();
        let voice = group().map(weight).fold(0.0, f32::max);
        for (answer, slot) in strangers.iter_mut().enumerate() {
            let same = || group().filter(|v| v.answer == answer);
            let Some(last) = same().map(|v| v.at).max() else { continue };
            slot.weight += voice * same().map(weight).sum::<f32>() / total;
            slot.sources += 1;
            slot.last = slot.last.max(last);
        }
    }
    std::array::from_fn(|i| Support {
        weight: known[i].weight + strangers[i].weight.min(STRANGERS_LIMIT),
        sources: known[i].sources + strangers[i].sources,
        last: known[i].last.max(strangers[i].last),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stranger(voter: u8, network: u8, answer: usize) -> Vote {
        Vote {
            voter: [voter; 16],
            network: [network; 16],
            established: false,
            checked: true,
            answer,
            at: i64::from(voter),
            weight: STRANGER,
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn a_network_of_strangers_has_one_voice() {
        let votes: Vec<Vote> = (0..6).map(|i| stranger(i, 1, usize::from(i % 3 == 0))).collect();
        let [no, yes] = tally::<2>(&votes, 0, |_| 1.0);
        assert!(close(no.weight + yes.weight, STRANGER), "{no:?} {yes:?}");
        assert_eq!((no.sources, yes.sources), (1, 1));
    }

    #[test]
    fn accounts_behind_one_network_speak_for_themselves() {
        let account = |voter| Vote { established: true, weight: 1.0, ..stranger(voter, 1, 0) };
        let [support] = tally::<1>(&[account(1), account(2), stranger(3, 1, 0)], 0, |_| 1.0);
        assert!(close(support.weight, 2.6));
        assert_eq!(support.sources, 3);
    }

    #[test]
    fn strangers_together_have_a_limit() {
        let votes: Vec<Vote> = (0..50).map(|i| stranger(i, i, 0)).collect();
        let [support] = tally::<1>(&votes, 0, |_| 1.0);
        assert!(close(support.weight, STRANGERS_LIMIT));
    }

    #[test]
    fn memory_is_bounded_and_accounts_stay() {
        let mut votes = vec![Vote { established: true, ..stranger(255, 255, 0) }];
        for i in 0..100 {
            cast(&mut votes, stranger(i, 1, 0));
        }
        assert_eq!(votes.len(), 1 + PER_NETWORK);
        for i in 0..2_000u16 {
            let mut vote = stranger(0, 0, 0);
            vote.voter[..2].copy_from_slice(&i.to_le_bytes());
            vote.network = vote.voter;
            cast(&mut votes, vote);
        }
        assert_eq!(votes.len(), PER_SUBJECT);
        assert!(votes.iter().any(|v| v.established));
    }
}
