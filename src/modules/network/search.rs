//! Accent-insensitive search on routes and stations.

use std::sync::{Arc, Mutex};

use super::model::Found;
use crate::carriers::selection::Selection;
use crate::core::sync::lock;
use crate::core::text::{normalize, typos};
use crate::timetable::Timetable;
use crate::timetable::model::{NONE, Route};
use crate::timetable::station_words::{Answer, Station};

/// What a search reads and the timetable does not hold: made once for each
/// timetable, because it takes longer than a search.
pub struct Index {
    version: String,
    /// Short and long name of each route, normalized.
    routes: Vec<(String, String)>,
}

impl Index {
    pub fn new(t: &Timetable) -> Self {
        let names = |r: &Route| {
            let short = normalize(t.text(r.short_name));
            let name = format!("{short} {}", normalize(t.text(r.long_name)));
            (short, name)
        };
        Self { version: t.version.clone(), routes: t.routes.iter().map(names).collect() }
    }
}

/// The index of the timetable in service.
#[derive(Default)]
pub struct SearchIndex(Mutex<Option<Arc<Index>>>);

impl SearchIndex {
    /// Blocking: some tens of milliseconds after a change of timetable.
    pub fn of(&self, t: &Timetable) -> Arc<Index> {
        let mut kept = lock(&self.0);
        match &*kept {
            Some(index) if index.version == t.version => index.clone(),
            _ => kept.insert(Arc::new(Index::new(t))).clone(),
        }
    }
}

/// A stop that is no such station, but whose name says so: after the prefixes.
const ONLY_BY_NAME: u32 = 20;

/// How well a name answers: tiers of the words, then their places in the name.
type Match = (u32, u32);

/// Every word must match, in any order. Lower is better; `None` = no match.
/// `tolerant` also accepts words with typing mistakes.
fn score(name: &str, words: &[&str], tolerant: bool) -> Option<Match> {
    let mut total = (0, 0);
    for word in words {
        let found = name.split(' ').enumerate().filter_map(|(i, candidate)| {
            let tier = if candidate == *word {
                0
            } else if candidate.starts_with(word) {
                10
            } else if word.len() >= 3 && candidate.contains(word) {
                30
            } else {
                40 + 20 * tolerant.then(|| typos(word, candidate)).flatten()? as u32
            };
            Some((tier, i.min(5) as u32))
        });
        let (tier, place) = found.min()?;
        total = (total.0 + tier, total.1 + place);
    }
    Some(total)
}

/// "gare de mons" for a station that is called "Mons".
struct Hinted<'a> {
    station: Station,
    name: Vec<&'a str>,
}

impl<'a> Hinted<'a> {
    fn new(words: &[&'a str]) -> Option<Self> {
        let station = Station::asked(words.iter().copied())?;
        let kept = words.iter().zip(&station.in_name).filter(|(_, is_name)| **is_name);
        let name = kept.map(|(word, _)| *word).collect();
        Some(Self { station, name })
    }

    /// The better of the name as typed and of the station. A name without the other
    /// words answers neither: most names are read once.
    fn score(&self, name: &str, words: &[&str], kinds: u8, tolerant: bool) -> Option<Match> {
        let (tier, place) = score(name, &self.name, tolerant)?;
        let as_station = self.station.answered_by(kinds, name.split(' ')).map(|a| match a {
            Answer::Kind => (tier, place),
            Answer::Name => (tier + ONLY_BY_NAME, place),
        });
        score(name, words, tolerant).into_iter().chain(as_station).min()
    }
}

fn best<K: Ord>(mut scored: Vec<(K, u32)>, limit: usize) -> Vec<u32> {
    scored.sort_unstable();
    scored.truncate(limit);
    scored.into_iter().map(|(_, index)| index).collect()
}

pub fn search(
    timetable: &Timetable,
    names: &Index,
    query: &str,
    wanted: &Selection,
    limit: usize,
) -> Found {
    let query = normalize(query);
    let words: Vec<&str> = query.split(' ').filter(|w| !w.is_empty()).take(6).collect();
    if words.is_empty() {
        return Found::default();
    }
    let hinted = Hinted::new(&words);
    let routes_with = |tolerant| {
        let scored = names.routes.iter().enumerate().filter_map(|(index, (short, name))| {
            // The exact line number always wins over words in the route name.
            let is_exact = *short == query;
            let points = if is_exact { (0, 0) } else { score(name, &words, tolerant)? };
            let key = (!is_exact, points, name.len());
            wanted.has_route(timetable, index as u32).then_some((key, index as u32))
        });
        best(scored.collect(), limit)
    };
    let stops_with = |tolerant| {
        let stops = timetable.stops.iter().enumerate();
        // Platforms are reached through their station.
        let scored = stops.filter(|(_, s)| s.parent == NONE).filter_map(|(index, stop)| {
            let names_of = timetable.search_names.get(index as u32).split('\n');
            // The same place in several languages: the best one counts.
            let matches = names_of.filter_map(|n| {
                let points = match &hinted {
                    Some(hinted) => hinted.score(n, &words, stop.kinds, tolerant),
                    None => score(n, &words, tolerant),
                };
                Some((points?, n.len()))
            });
            let ((tier, place), length) = matches.min()?;
            // Those that no line serves any more come last.
            let is_unserved = stop.kinds == 0;
            let key = (is_unserved, tier, timetable.importance(index as u32), place, length);
            wanted.has_stop(timetable, index as u32).then_some((key, index as u32))
        });
        best(scored.collect(), limit)
    };
    let (mut routes, mut stops) = (routes_with(false), stops_with(false));
    // Only then: a good spelling must not be drowned in look-alikes.
    if stops.is_empty() {
        stops = stops_with(true);
        if routes.is_empty() {
            routes = routes_with(true);
        }
    }
    Found { routes, stops }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_accents_and_punctuation() {
        assert_eq!(normalize("LIÈGE  Saint-Lambert (Pl.)"), "liege saint lambert pl");
        assert_eq!(normalize("Cœur e\u{301}te"), "coeur ete");
    }

    #[test]
    fn scores_exact_words_first_in_any_order() {
        let exact = score("liege opera", &["opera", "liege"], false).unwrap();
        let prefix = score("liege operateur", &["opera", "liege"], false).unwrap();
        assert!(exact < prefix);
        assert!(score("liege opera", &["opera", "namur"], false).is_none());
        assert!(score("liege opera", &["er"], false).is_none());
    }

    #[test]
    fn typing_mistakes_are_forgiven() {
        assert!(score("liege guillemins", &["liege", "guilemins"], false).is_none());
        assert!(score("liege guillemins", &["liege", "guilemins"], true).is_some());
        let t = crate::testing::line_timetable();
        let index = Index::new(&t);
        let names = |query: &str| -> Vec<String> {
            let found = search(&t, &index, query, &Selection::default(), 5).stops.into_iter();
            found.map(|s| t.text(t.stops[s as usize].name).to_owned()).collect()
        };
        assert_eq!(names("NAMUR citadele"), ["Namur Citadelle"]);
        assert_eq!(names("nmaur hopital"), ["Namur Hôpital"]);
        assert!(names("namur zoo").is_empty());
        // "Namur Gare" is a bus stop here: its name tells the kind.
        assert_eq!(names("station de namur"), ["Namur Gare"]);
        assert_eq!(names("NAMUR sncb"), ["Namur Gare"]);
        assert!(names("sncb zoo").is_empty());
    }
}
