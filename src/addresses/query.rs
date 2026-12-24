//! Ranking. A cheap pass over all streets keeps the best few hundred, which are
//! then scored word by word. Costs are integers, lower is better.

use std::collections::HashSet;
use std::io;

use super::format::{AddressIndex, CELL_LAT, CELL_LON, HouseEntry, Street, cell_key};
use super::text::{
    House, Word, allowed_typos, is_filler, is_street_type, letters, name_words, parse_query,
    word_cost,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Address,
    Street,
    Place,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub kind: Kind,
    pub label: String,
    pub municipality: String,
    pub postal_code: String,
    pub lat: f64,
    pub lon: f64,
    /// Lower is better, 0 is perfect. Usable to merge with stops.
    pub cost: u32,
}

/// Kept for the second pass.
const SHORTLIST: usize = 400;
const MISSING_CONTENT: u16 = 400;
const MISSING_TYPE: u16 = 100;
const MISSING_FILLER: u16 = 30;
/// Words of the name that were not typed.
const EXTRA_CONTENT: u32 = 60;
const EXTRA_TYPE: u32 = 25;
const EXTRA_FILLER: u32 = 5;
const HOUSE_ABSENT: u32 = 200;
const HOUSE_OTHER_SUFFIX: u32 = 20;
const HOUSE_IN_RANGE: u32 = 30;
/// A complete street name typed in order: "rue de dinant namur" is in Namur.
const IN_ORDER_BONUS: u32 = 30;
const OFFSET: u32 = IN_ORDER_BONUS;
/// Another village of the same municipality: people often name the wrong one.
const NEXT_VILLAGE: u16 = 90;
/// Results this much worse than the first one are noise.
const TAIL: u32 = 350;

fn missing_cost(word: &Word) -> u16 {
    if word.filler {
        MISSING_FILLER
    } else if word.street_type {
        MISSING_TYPE
    } else {
        MISSING_CONTENT
    }
}

fn best_cost(word: &Word, open: bool, target: &str) -> Option<u16> {
    // Only the typed form can be unfinished; an abbreviation is a whole word.
    word.readings.iter().enumerate().filter_map(|(i, r)| word_cost(r, target, open && i == 0)).min()
}

/// Metres to a cost of 0 to 100: always below one typo.
pub(super) fn distance_cost(meters: f64) -> u32 {
    ((1.0 + meters / 500.0).log2() * 14.0).min(100.0) as u32
}

fn near_cost(near: Option<(i32, i32)>, lat: i32, lon: i32) -> u32 {
    let Some((y, x)) = near else { return 0 };
    distance_cost((f64::from(lat - y) * 1.112).hypot(f64::from(lon - x) * 0.712))
}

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

    /// First pass: the cost of each query word for every street.
    fn shortlist(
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

    /// Second pass: compares the query with the names of one street.
    fn score(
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

    /// Municipalities and villages. Every word has to match.
    fn search_places(&self, words: &[Word], near: Option<(i32, i32)>) -> Vec<Hit> {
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

/// How well the town words fit one name of the town: "mons" is Mons before
/// Mons-lez-Liège, and "namur" is the village Namur before the others.
fn town_extra(towns: &[Vec<String>], typed: &[(&Word, bool)]) -> u32 {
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
