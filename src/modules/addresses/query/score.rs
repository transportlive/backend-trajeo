//! Second pass: the cost of one street, word by word.

use super::{Candidate, Reading, TownCosts};
use crate::modules::addresses::format::AddressIndex;
use crate::modules::addresses::text::{Word, is_filler, is_street_type, name_words, word_cost};

pub(super) const HOUSE_ABSENT: u32 = 200;

pub(super) const MISSING_CONTENT: u16 = 400;

pub(super) const MISSING_TYPE: u16 = 100;

pub(super) const MISSING_FILLER: u16 = 30;

/// Words of the name that were not typed.
pub(super) const EXTRA_CONTENT: u32 = 60;

pub(super) const EXTRA_TYPE: u32 = 25;

pub(super) const EXTRA_FILLER: u32 = 5;

/// A complete street name typed in order: "rue de dinant namur" is in Namur.
pub(super) const IN_ORDER_BONUS: u32 = 30;

pub(super) const OFFSET: u32 = IN_ORDER_BONUS;

pub(super) fn missing_cost(word: &Word) -> u16 {
    if word.filler {
        MISSING_FILLER
    } else if word.street_type {
        MISSING_TYPE
    } else {
        MISSING_CONTENT
    }
}

pub(super) fn best_cost(word: &Word, open: bool, target: &str) -> Option<u16> {
    // Only the typed form can be unfinished; an abbreviation is a whole word.
    word.readings.iter().enumerate().filter_map(|(i, r)| word_cost(r, target, open && i == 0)).min()
}

/// Metres to a cost of 0 to 100: always below one typo.
pub(in crate::modules::addresses) fn distance_cost(meters: f64) -> u32 {
    ((1.0 + meters / 500.0).log2() * 14.0).min(100.0) as u32
}

pub(super) fn near_cost(near: Option<(i32, i32)>, lat: i32, lon: i32) -> u32 {
    let Some((y, x)) = near else { return 0 };
    distance_cost((f64::from(lat - y) * 1.112).hypot(f64::from(lon - x) * 0.712))
}

/// How well the town words fit one name of the town: "mons" is Mons before
/// Mons-lez-Liège, and "namur" is the village Namur before the others.
pub(super) fn town_extra(towns: &[Vec<String>], typed: &[(&Word, bool)]) -> u32 {
    if typed.iter().all(|(w, _)| w.house.is_some()) {
        return 0;
    }
    let rest = |town: &Vec<String>| {
        let left = town
            .iter()
            .filter(|t| {
                !is_filler(t) && !typed.iter().any(|(w, open)| best_cost(w, *open, t).is_some())
            })
            .count() as u32;
        (left * 10).min(30)
    };
    let filled = |town: &&Vec<String>| !town.is_empty();
    let best = towns.iter().filter(filled).map(rest).min().unwrap_or(0);
    let village = towns.last().filter(filled).map_or(0, rest);
    best + if village > best { 10 } else { 0 }
}

impl AddressIndex {
    /// Second pass: compares the query with the names of one street.
    pub(super) fn score(
        &self,
        words: &[Word],
        town_costs: &TownCosts,
        near: Option<(i32, i32)>,
        index: usize,
        reading: Reading,
    ) -> Option<Candidate> {
        let street = self.street(index);
        let locality = self.locality(usize::from(street.locality));
        let used: Vec<(&Word, bool)> = words
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != reading)
            .map(|(i, w)| (w, i + 1 == words.len()))
            .collect();

        let towns: Vec<Vec<String>> =
            locality.names.iter().map(|n| name_words(self.string(*n))).collect();
        let town_costs: Vec<u16> = town_costs
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != reading)
            .map(|(_, costs)| costs[usize::from(street.locality)])
            .collect();

        let mut best: Option<(u32, usize)> = None;
        for (name_index, name) in street.names.iter().enumerate().filter(|(_, n)| **n != 0) {
            let name = name_words(self.string(*name));
            let table: Vec<Vec<Option<u16>>> = used
                .iter()
                .map(|(word, open)| name.iter().map(|n| best_cost(word, *open, n)).collect())
                .collect();
            let mut covered = vec![false; name.len()];
            let mut in_town = Vec::new();
            let mut cost = OFFSET;
            let mut street_matched = false;
            for (row, ((word, open), town)) in table.iter().zip(used.iter().zip(&town_costs)) {
                let own = row.iter().flatten().min().copied();
                let missing = missing_cost(word);
                if let Some(own) = own.filter(|o| *o < missing) {
                    for (done, c) in covered.iter_mut().zip(row) {
                        *done |= *c == Some(own);
                    }
                    if own <= *town {
                        street_matched |= !word.filler;
                        cost += u32::from(own);
                        continue;
                    }
                }
                cost += u32::from((*town).min(missing));
                if *town < missing {
                    in_town.push((*word, *open));
                }
            }
            if !street_matched {
                continue;
            }
            for (word, _) in name.iter().zip(&covered).filter(|(_, done)| !**done) {
                cost += if is_filler(word) {
                    EXTRA_FILLER
                } else if is_street_type(word) {
                    EXTRA_TYPE
                } else {
                    EXTRA_CONTENT
                };
            }
            let in_order = name.len() <= table.len()
                && (0..=table.len() - name.len())
                    .any(|start| (0..name.len()).all(|j| table[start + j][j].is_some()));
            if in_order {
                cost -= IN_ORDER_BONUS;
            }
            cost += town_extra(&towns, &in_town);
            if best.is_none_or(|(c, _)| cost < c) {
                best = Some((cost, name_index));
            }
        }
        let (mut cost, name) = best?;
        cost += near_cost(near, street.lat, street.lon);
        cost += 10 - u32::from(locality.weight.min(10));
        if let Some(wanted) = reading.and_then(|i| words[i].house.as_ref())
            && (wanted.number < street.lowest || wanted.number > street.highest)
        {
            cost += HOUSE_ABSENT;
        }
        Some(Candidate { street: index, reading, cost, name })
    }
}
