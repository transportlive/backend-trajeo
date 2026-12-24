//! Ranking. A cheap pass over all streets keeps the best few hundred, which are
//! then scored word by word. Costs are integers, lower is better.

mod places;
mod score;
mod shortlist;

use std::collections::HashSet;
use std::io;

use super::format::{AddressIndex, CELL_LAT, CELL_LON, HouseEntry, Street, cell_key};
use super::model::{Hit, Kind};
use super::text::{House, Word, parse_query};
use score::HOUSE_ABSENT;
pub(super) use score::distance_cost;

const HOUSE_OTHER_SUFFIX: u32 = 20;
const HOUSE_IN_RANGE: u32 = 30;
/// Results this much worse than the first one are noise.
const TAIL: u32 = 350;

fn to_fixed((lat, lon): (f64, f64)) -> Option<(i32, i32)> {
    let valid = (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon);
    valid.then(|| ((lat * 1e5).round() as i32, (lon * 1e5).round() as i32))
}

/// Which word is read as the house number, if any.
type Reading = Option<usize>;

/// Cost of each query word for each locality.
type TownCosts = Vec<Vec<u16>>;

struct Candidate {
    street: usize,
    reading: Reading,
    cost: u32,
    name: usize,
}

impl AddressIndex {
    /// Search as you type. `limit` results at most, best first.
    pub fn search(
        &self,
        query: &str,
        near: Option<(f64, f64)>,
        limit: usize,
    ) -> io::Result<Vec<Hit>> {
        let words = parse_query(query);
        if words.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let near = near.and_then(to_fixed);
        let mut hits = self.search_words(&words, near, limit)?;
        // Nothing good: the user may have joined or split words.
        if hits.first().is_none_or(|h| h.cost >= u32::from(super::text::TYPO_COST))
            && let Some(other) = self.respace(&words)
        {
            hits.extend(self.search_words(&other, near, limit)?);
            hits.sort_by_key(|h| h.cost);
            let mut seen = HashSet::new();
            hits.retain(|h| seen.insert(h.label.clone()));
            hits.truncate(limit);
        }
        Ok(hits)
    }

    fn find_word(&self, text: &str) -> bool {
        let (mut low, mut high) = (0, self.word_count());
        while low < high {
            let middle = (low + high) / 2;
            match self.word(middle).text.cmp(text) {
                std::cmp::Ordering::Equal => return true,
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
            }
        }
        false
    }

    /// "grandplace" -> "grand place", "berg strasse" -> "bergstrasse".
    fn respace(&self, words: &[Word]) -> Option<Vec<Word>> {
        let mut out: Vec<Word> = Vec::new();
        let mut changed = false;
        let mut i = 0;
        while i < words.len() {
            let text = &words[i].readings[0];
            if words[i].house.is_none() {
                if let Some(next) = words.get(i + 1).filter(|n| n.house.is_none()) {
                    let joined = format!("{text}{}", next.readings[0]);
                    if joined.len() >= 6 && self.find_word(&joined) {
                        out.push(Word::new(&joined, None));
                        changed = true;
                        i += 2;
                        continue;
                    }
                }
                if text.len() >= 6 && !self.find_word(text) {
                    let cut = (2..=text.len() - 3)
                        .find(|&k| self.find_word(&text[..k]) && self.find_word(&text[k..]));
                    if let Some(k) = cut {
                        out.push(Word::new(&text[..k], None));
                        out.push(Word::new(&text[k..], None));
                        changed = true;
                        i += 1;
                        continue;
                    }
                }
            }
            out.push(words[i].clone());
            i += 1;
        }
        changed.then_some(out)
    }

    fn search_words(
        &self,
        words: &[Word],
        near: Option<(i32, i32)>,
        limit: usize,
    ) -> io::Result<Vec<Hit>> {
        let (shortlist, towns) = self.shortlist(words, near);
        let mut candidates: Vec<Candidate> = shortlist
            .into_iter()
            .filter_map(|(street, reading)| self.score(words, &towns, near, street, reading))
            .collect();
        candidates.sort_by_key(|c| (c.cost, c.street));

        let mut hits = self.search_places(words, near);
        hits.sort_by_key(|h| h.cost);
        hits.truncate(limit);

        // Reading a house list costs one small disk read, so stop as soon as no
        // later candidate can enter the results.
        let mut found: Vec<Hit> = Vec::new();
        let mut seen = HashSet::new();
        for c in &candidates {
            if found.len() >= limit {
                found.sort_by_key(|h| h.cost);
                if found[limit - 1].cost <= c.cost {
                    break;
                }
            }
            let street = self.street(c.street);
            let house = match c.reading {
                Some(at) => {
                    let Some(wanted) = &words[at].house else { continue };
                    self.find_house(&street, wanted)?
                }
                None => None,
            };
            let hit = self.street_hit(&street, c, house);
            // One street may span several localities.
            if hit.kind == Kind::Address || seen.insert((street.group, hit.kind == Kind::Street)) {
                if let Some(same) = found.iter_mut().find(|h| h.label == hit.label) {
                    if hit.cost < same.cost {
                        *same = hit;
                    }
                } else {
                    found.push(hit);
                }
            }
        }
        hits.extend(found);
        hits.sort_by_key(|h| h.cost);
        hits.truncate(limit);
        if let Some(best) = hits.first().map(|h| h.cost) {
            hits.retain(|h| h.cost <= best + TAIL);
        }
        Ok(hits)
    }

    /// The house, its position and an extra cost. The first value is `None` when
    /// the number is unknown: the position is then the closest known number.
    fn find_house(
        &self,
        street: &Street,
        wanted: &House,
    ) -> io::Result<Option<(Option<String>, HouseEntry, u32)>> {
        let in_range = wanted.number >= street.lowest && wanted.number <= street.highest;
        let houses = self.houses(street)?;
        let label = |h: &HouseEntry| Some(format!("{}{}", h.number, self.suffix(h.suffix)));
        let mut best: Option<(u32, &HouseEntry)> = None;
        for house in &houses {
            let suffix = super::text::fold(self.suffix(house.suffix));
            let cost = if house.number == wanted.number {
                if suffix == wanted.suffix {
                    0
                } else if suffix.is_empty() {
                    HOUSE_OTHER_SUFFIX
                } else {
                    HOUSE_OTHER_SUFFIX + 1
                }
            } else if suffix.parse::<u16>().is_ok_and(|end| {
                // "255/257" covers 257, but "3/12" is box 12.
                (house.number..=end).contains(&wanted.number) && end - house.number <= 12
            }) && wanted.suffix.is_empty()
            {
                HOUSE_IN_RANGE
            } else {
                continue;
            };
            if best.is_none_or(|(c, _)| cost < c) {
                best = Some((cost, house));
            }
        }
        if let Some((cost, house)) = best {
            return Ok(Some((label(house), *house, cost)));
        }
        // Even and odd numbers face each other: stay on the same side.
        let closest = houses.iter().min_by_key(|h| {
            let gap = u32::from(h.number.abs_diff(wanted.number));
            gap + if gap % 2 == 1 { 4 } else { 0 }
        });
        // `score` has already counted numbers outside the range of the street.
        let extra = if in_range { HOUSE_ABSENT } else { 0 };
        Ok(closest.map(|h| (None, *h, extra)))
    }

    fn street_hit(
        &self,
        street: &Street,
        c: &Candidate,
        house: Option<(Option<String>, HouseEntry, u32)>,
    ) -> Hit {
        let locality = self.locality(usize::from(street.locality));
        // German names go together, the rest falls back to French.
        let municipality = match (c.name, locality.names) {
            (1, [_, de, _, _]) if de != 0 => self.string(de),
            (_, [fr, ..]) => self.string(fr),
        };
        let village = match self.string(locality.names[3]) {
            _ if c.name == 1 => municipality,
            "" => municipality,
            village => village,
        };
        let name = self.string(street.names[c.name]);
        let (number, lat, lon, extra) = match house {
            Some((number, h, extra)) => (number, h.lat, h.lon, extra),
            None => (None, street.lat, street.lon, 0),
        };
        let code = locality.postal_code;
        let (kind, label) = match number {
            Some(number) => (Kind::Address, format!("{name} {number}, {code} {village}")),
            None => (Kind::Street, format!("{name}, {code} {village}")),
        };
        Hit {
            kind,
            label,
            municipality: municipality.to_owned(),
            postal_code: code.to_string(),
            lat: f64::from(lat) / 1e5,
            lon: f64::from(lon) / 1e5,
            cost: c.cost + extra,
        }
    }

    /// The closest address within `max_meters` (at most about 250 m).
    pub fn reverse(&self, lat: f64, lon: f64, max_meters: f64) -> io::Result<Option<Hit>> {
        let Some((y, x)) = to_fixed((lat, lon)) else { return Ok(None) };
        let (row, column) = (y / CELL_LAT, x / CELL_LON);
        let mut streets = Vec::new();
        for r in row - 1..=row + 1 {
            for c in column - 1..=column + 1 {
                if (0..=0xffff).contains(&r) && (0..=0xffff).contains(&c) {
                    streets.extend(self.cell_streets(cell_key(r, c))?);
                }
            }
        }
        streets.sort_unstable();
        streets.dedup();
        let shrink = lat.to_radians().cos();
        let mut best: Option<(f64, usize, HouseEntry)> = None;
        for index in streets {
            for house in self.houses(&self.street(index))? {
                let meters =
                    (f64::from(house.lat - y)).hypot(f64::from(house.lon - x) * shrink) * 1.11195;
                if meters <= max_meters && best.is_none_or(|(m, ..)| meters < m) {
                    best = Some((meters, index, house));
                }
            }
        }
        Ok(best.map(|(_, index, house)| {
            let street = self.street(index);
            let name = street.names.iter().position(|n| *n != 0).unwrap_or(0);
            let number = format!("{}{}", house.number, self.suffix(house.suffix));
            let candidate = Candidate { street: index, reading: None, cost: 0, name };
            self.street_hit(&street, &candidate, Some((Some(number), house, 0)))
        }))
    }
}
