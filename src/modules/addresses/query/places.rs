//! Municipalities and villages by name or postal code.

use super::score::{EXTRA_CONTENT, MISSING_FILLER, best_cost, near_cost};
use crate::modules::addresses::format::AddressIndex;
use crate::modules::addresses::model::{Hit, Kind};
use crate::modules::addresses::text::{Word, is_filler, name_words};

impl AddressIndex {
    /// Municipalities and villages. Every word has to match.
    pub(super) fn search_places(&self, words: &[Word], near: Option<(i32, i32)>) -> Vec<Hit> {
        let mut hits = Vec::new();
        for index in 0..self.place_count() {
            let place = self.place(index);
            let code = place.postal_code.to_string();
            let mut best: Option<(u32, &str)> = None;
            for text in place.names.iter().filter(|n| **n != 0).map(|n| self.string(*n)) {
                let name = name_words(text);
                let mut covered = vec![false; name.len()];
                let mut cost = 0;
                for (i, word) in words.iter().enumerate() {
                    let open = i + 1 == words.len();
                    let in_name = name
                        .iter()
                        .enumerate()
                        .filter_map(|(j, n)| best_cost(word, open, n).map(|c| (c, j)))
                        .min();
                    if let Some((c, j)) = in_name {
                        covered[j] = true;
                        cost += u32::from(c);
                    } else if let Some(c) = best_cost(word, open, &code) {
                        cost += u32::from(c);
                    } else if word.filler {
                        cost += u32::from(MISSING_FILLER);
                    } else {
                        cost = u32::MAX;
                        break;
                    }
                }
                if cost == u32::MAX {
                    continue;
                }
                let extra =
                    name.iter().zip(&covered).filter(|(w, done)| !**done && !is_filler(w)).count()
                        as u32;
                // A postal code alone names all its villages equally.
                let extra = if covered.contains(&true) { extra * EXTRA_CONTENT } else { 0 };
                if best.is_none_or(|(c, _)| cost + extra < c) {
                    best = Some((cost + extra, text));
                }
            }
            let Some((cost, name)) = best else { continue };
            let [fr, de] = place.municipality.map(|n| self.string(n));
            let municipality = if name == de { de } else { fr };
            let label = if municipality == name || place.names[1] != 0 {
                format!("{code} {name}")
            } else {
                format!("{code} {name} ({municipality})")
            };
            hits.push(Hit {
                kind: Kind::Place,
                label,
                municipality: municipality.to_owned(),
                postal_code: code,
                lat: f64::from(place.lat) / 1e5,
                lon: f64::from(place.lon) / 1e5,
                cost: cost + near_cost(near, place.lat, place.lon) / 2 + 10
                    - u32::from(place.weight.min(10)),
            });
        }
        hits
    }
}
