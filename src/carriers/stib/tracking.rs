//! Which vehicle of this refresh is which one of the previous refresh. The feed
//! gives no vehicle id: on one line and in one direction, vehicles keep their
//! order and move forward at a plausible speed.

use std::collections::HashMap;

use super::placing::{Place, along_other};
use crate::core::random::random_u32;
use crate::core::time::Day;
use crate::timetable::Timetable;

/// Fastest advance: the metro reaches 72 km/h.
const FASTEST: f64 = 22.0;
/// Usual one, stops included.
const USUAL: f64 = 5.0;
const SLACK_METERS: f64 = 250.0;
/// Positions jitter backwards a little.
const BACK_METERS: f64 = 100.0;
/// A vehicle missing for longer than this is a new one when it comes back.
const FORGET_SECONDS: i64 = 180;
/// Cost of leaving one unmatched: more than any plausible match.
const UNMATCHED: f64 = 1e6;

/// Vehicles followed in a group, those out of sight included. The longest line has
/// some tens; all the pairs are compared.
const MOST: usize = 200;

/// Line, and direction as the feed names it.
type Group = (u32, String);

#[derive(Clone, Debug)]
pub(super) struct Tracked {
    pub(super) key: String,
    pub(super) place: Place,
    pub(super) seen: i64,
    pub(super) day: Day,
    /// Trip supposed to be this one, and the pattern it was chosen for.
    pub(super) guess: Option<(String, u32)>,
}

#[derive(Default)]
pub(super) struct Tracker {
    version: String,
    groups: HashMap<Group, Vec<Tracked>>,
}

/// Matches two sorted lists without crossings, as many as possible, then at the
/// lowest cost. Gives the index in `old` for each of `new`.
fn align(old: usize, new: usize, cost: impl Fn(usize, usize) -> Option<f64>) -> Vec<Option<usize>> {
    let width = new + 1;
    let mut best = vec![0.0f64; (old + 1) * width];
    for i in 0..=old {
        for j in 0..=new {
            if i == 0 || j == 0 {
                best[i * width + j] = (i + j) as f64 * UNMATCHED;
                continue;
            }
            let skip = best[(i - 1) * width + j].min(best[i * width + j - 1]) + UNMATCHED;
            let pair = cost(i - 1, j - 1).map(|c| best[(i - 1) * width + j - 1] + c);
            best[i * width + j] = pair.map_or(skip, |p| p.min(skip));
        }
    }
    let mut result = vec![None; new];
    let (mut i, mut j) = (old, new);
    while i > 0 && j > 0 {
        let here = best[i * width + j];
        if here == best[(i - 1) * width + j] + UNMATCHED {
            i -= 1;
        } else if here == best[i * width + j - 1] + UNMATCHED {
            j -= 1;
        } else {
            (i, j) = (i - 1, j - 1);
            result[j] = Some(i);
        }
    }
    result
}

impl Tracker {
    /// Indexes of the patterns change with the timetable.
    pub(super) fn follow_timetable(&mut self, t: &Timetable) {
        if self.version != t.version {
            *self = Self { version: t.version.clone(), groups: HashMap::new() };
        }
    }

    /// Follows the vehicles of one line in one direction.
    pub(super) fn update(
        &mut self,
        t: &Timetable,
        group: Group,
        places: Vec<Place>,
        (now, day): (i64, Day),
    ) -> &mut [Tracked] {
        let mut places = places;
        places.truncate(MOST);
        let tracks = self.groups.entry(group).or_default();
        tracks.retain(|track| now - track.seen <= FORGET_SECONDS && now >= track.seen);
        // All the distances on one variant, the longest here.
        let patterns = places.iter().chain(tracks.iter().map(|track| &track.place));
        let frame =
            patterns.map(|p| p.pattern).max_by_key(|&p| (t.patterns[p as usize].stop_count, p));
        let along = |place: &Place| {
            frame.and_then(|frame| along_other(t, place, frame)).unwrap_or(place.along)
        };
        let mut old: Vec<(f64, Tracked)> =
            std::mem::take(tracks).into_iter().map(|track| (along(&track.place), track)).collect();
        let mut new: Vec<(f64, Place)> = places.into_iter().map(|p| (along(&p), p)).collect();
        old.sort_by(|a, b| a.0.total_cmp(&b.0));
        new.sort_by(|a, b| a.0.total_cmp(&b.0));
        let matches = align(old.len(), new.len(), |i, j| {
            let elapsed = (now - old[i].1.seen) as f64;
            let advance = new[j].0 - old[i].0;
            let possible = -BACK_METERS..=FASTEST * elapsed + SLACK_METERS;
            possible.contains(&advance).then(|| (advance - USUAL * elapsed).abs())
        });
        let mut old: Vec<Option<Tracked>> = old.into_iter().map(|(_, track)| Some(track)).collect();
        let mut current: Vec<Tracked> = Vec::with_capacity(new.len());
        for ((_, place), known) in new.into_iter().zip(matches) {
            let known = known.and_then(|i| old[i].take());
            current.push(match known {
                Some(track) => Tracked { place, seen: now, ..track },
                None => Tracked {
                    key: format!("stib:~{:08x}", random_u32()),
                    place,
                    seen: now,
                    day,
                    guess: None,
                },
            });
        }
        let count = current.len();
        // Those not seen this time wait for the next one.
        current.extend(old.into_iter().flatten().take(MOST - count));
        *tracks = current;
        &mut tracks[..count]
    }

    /// Drops the lines that are not in the feed any more.
    pub(super) fn forget(&mut self, now: i64) {
        self.groups.retain(|_, tracks| tracks.iter().any(|t| now - t.seen <= FORGET_SECONDS));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_never_cross_and_are_as_many_as_possible() {
        let match_all = |old: &[f64], new: &[f64]| {
            align(old.len(), new.len(), |i, j| {
                let advance = new[j] - old[i];
                (-100.0..700.0).contains(&advance).then(|| (advance - 100.0).abs())
            })
        };
        // Two vehicles close to each other move on together.
        assert_eq!(match_all(&[0.0, 50.0], &[100.0, 160.0]), [Some(0), Some(1)]);
        // The first one ended its trip, another begins.
        assert_eq!(match_all(&[1_000.0, 5_000.0], &[0.0, 1_100.0]), [None, Some(0)]);
        assert_eq!(match_all(&[], &[1.0]), [None]);
        assert!(match_all(&[1.0], &[]).is_empty());
        // Too far to be the same.
        assert_eq!(match_all(&[0.0], &[3_000.0]), [None]);
    }
}
