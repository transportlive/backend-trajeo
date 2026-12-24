//! First pass: a cheap look at every street.

use super::score::{HOUSE_ABSENT, MISSING_CONTENT, best_cost, missing_cost, near_cost};
use super::{Reading, TownCosts};
use crate::modules::addresses::format::AddressIndex;
use crate::modules::addresses::text::{Word, allowed_typos, letters};

/// Kept for the second pass.
const SHORTLIST: usize = 400;

/// Another village of the same municipality: people often name the wrong one.
const NEXT_VILLAGE: u16 = 90;

impl AddressIndex {
    /// First pass: the cost of each query word for every street.
    pub(super) fn shortlist(
        &self,
        words: &[Word],
        near: Option<(i32, i32)>,
    ) -> (Vec<(usize, Reading)>, TownCosts) {
        let streets = self.street_count();
        let mut readings: Vec<Reading> = vec![None];
        readings.extend(
            (0..words.len())
                .filter(|&i| words.len() > 1 && words[i].house.is_some())
                .map(Some)
                .take(4),
        );
        let mut totals: Vec<Vec<u16>> = vec![vec![0; streets]; readings.len()];
        let mut costs = vec![0u16; streets];
        let mut locality_costs = vec![0u16; self.locality_count()];
        let mut limits = vec![0u32; readings.len()];
        let mut town_costs = TownCosts::with_capacity(words.len());
        let contents = |skip: Reading| {
            let n = words
                .iter()
                .enumerate()
                .filter(|(i, w)| w.is_content() && Some(*i) != skip)
                .count() as u32;
            // One word may be unknown, never the only one.
            u32::from(n >= 2)
        };
        for (limit, reading) in limits.iter_mut().zip(&readings) {
            *limit =
                contents(*reading) * u32::from(MISSING_CONTENT) + u32::from(MISSING_CONTENT) - 1;
        }

        for (at, word) in words.iter().enumerate() {
            let missing = missing_cost(word);
            costs.fill(missing);
            locality_costs.fill(missing);
            let open = at + 1 == words.len();
            let typed: Vec<(&str, u64, u32)> = word
                .readings
                .iter()
                .map(|r| (r.as_str(), letters(r), allowed_typos(r) as u32))
                .collect();
            for i in 0..self.word_count() {
                let entry = self.word(i);
                // Letters absent from the indexed word are all typos.
                if !typed
                    .iter()
                    .any(|(_, mask, allowed)| (mask & !entry.letters).count_ones() <= *allowed)
                {
                    continue;
                }
                let Some(cost) = best_cost(word, open, entry.text).filter(|c| *c < missing) else {
                    continue;
                };
                for street in self.postings(entry.streets) {
                    costs[street] = costs[street].min(cost);
                }
                for locality in self.postings(entry.localities) {
                    locality_costs[locality] = locality_costs[locality].min(cost + 1);
                }
            }
            self.spread_to_municipality(&mut locality_costs);
            for (i, cost) in locality_costs.iter().enumerate().filter(|(_, c)| **c < missing) {
                let locality = self.locality(i);
                for c in &mut costs[locality.first_street as usize..locality.end_street as usize] {
                    *c = (*c).min(*cost);
                }
            }
            town_costs.push(locality_costs.clone());
            for (total, reading) in totals.iter_mut().zip(&readings) {
                if *reading != Some(at) {
                    for (t, c) in total.iter_mut().zip(&costs) {
                        *t += c;
                    }
                }
            }
        }

        let mut kept: Vec<(u32, u32, Reading)> = Vec::new();
        for ((total, reading), limit) in totals.iter().zip(&readings).zip(limits) {
            let wanted = reading.and_then(|i| words[i].house.as_ref());
            for (index, cost) in total.iter().enumerate() {
                let mut cost = u32::from(*cost);
                if cost > limit {
                    continue;
                }
                if near.is_some() || wanted.is_some() {
                    let street = self.street(index);
                    cost += near_cost(near, street.lat, street.lon);
                    if wanted.is_some_and(|h| h.number < street.lowest || h.number > street.highest)
                    {
                        cost += HOUSE_ABSENT;
                    }
                }
                kept.push((cost, index as u32, *reading));
            }
        }
        if kept.len() > SHORTLIST {
            kept.select_nth_unstable(SHORTLIST);
            kept.truncate(SHORTLIST);
        }
        (
            kept.into_iter().map(|(_, street, reading)| (street as usize, reading)).collect(),
            town_costs,
        )
    }

    /// Localities are sorted by municipality, so its villages are neighbours.
    fn spread_to_municipality(&self, costs: &mut [u16]) {
        let mut start = 0;
        while start < costs.len() {
            let town = self.locality(start).names[..3].to_vec();
            let len =
                (start..costs.len()).take_while(|&i| self.locality(i).names[..3] == town).count();
            let group = &mut costs[start..start + len];
            let spread = group.iter().min().map_or(u16::MAX, |c| c.saturating_add(NEXT_VILLAGE));
            for cost in group {
                *cost = (*cost).min(spread);
            }
            start += len;
        }
    }
}
