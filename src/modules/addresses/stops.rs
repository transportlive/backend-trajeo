//! Stops scored on the scale of the addresses, so that both can be merged.

use super::text::{Word, is_filler, name_words, parse_query, word_cost};
use crate::core::geo::distance;
use crate::timetable::Timetable;
use crate::timetable::model::{NONE, Stop};
use crate::timetable::station_words::{Answer, Station};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StopHit {
    pub stop: u32,
    /// Same scale as `Hit::cost`.
    pub cost: u32,
}

/// Words of the name that were not typed.
const EXTRA_WORD: u32 = 15;
const MISSING_FILLER: u32 = 30;
/// A stop that is no such station, but whose name says so.
const ONLY_BY_NAME: u32 = 20;

/// What the words cost, and what the words of the name that were not typed cost.
fn name_cost(words: &[Word], name: &[String]) -> Option<(u32, u32)> {
    let mut covered = vec![false; name.len()];
    let mut total = 0;
    for (at, word) in words.iter().enumerate() {
        let open = at + 1 == words.len();
        let best = name
            .iter()
            .enumerate()
            .filter_map(|(i, target)| {
                let readings = word.readings.iter().enumerate();
                let costs =
                    readings.filter_map(|(r, text)| word_cost(text, target, open && r == 0));
                costs.min().map(|cost| (cost, i))
            })
            .min();
        match best {
            Some((cost, i)) => {
                covered[i] = true;
                total += u32::from(cost);
            }
            None if word.filler => total += MISSING_FILLER,
            None => return None,
        }
    }
    let missed = name.iter().zip(&covered).filter(|(w, done)| !**done && !is_filler(w)).count();
    covered.contains(&true).then_some((total, missed as u32 * EXTRA_WORD))
}

/// "gare de mons" for a station that is called "Mons".
struct Hinted {
    station: Station,
    name: Vec<Word>,
}

impl Hinted {
    fn new(words: &[Word]) -> Option<Self> {
        let station = Station::asked(words.iter().map(|w| w.readings[0].as_str()))?;
        let kept = words.iter().zip(&station.in_name).filter(|(_, is_name)| **is_name);
        let name: Vec<Word> = kept.map(|(word, _)| word.clone()).collect();
        name.iter().any(|w| !w.filler).then_some(Self { station, name })
    }

    /// The better of the name as typed and of the station. A name without the other
    /// words answers neither: most names are read once.
    fn cost(&self, words: &[Word], name: &[String], kinds: u8) -> Option<u32> {
        let (typed, extra) = name_cost(&self.name, name)?;
        let answer = self.station.answered_by(kinds, name.iter().map(String::as_str));
        let as_station = answer.map(|answer| match answer {
            // "Gare de Gand" is any station of Ghent: the main one comes first.
            Answer::Kind => typed,
            Answer::Name => typed + extra + ONLY_BY_NAME,
        });
        cost_as_typed(words, name).into_iter().chain(as_station).min()
    }
}

fn cost_as_typed(words: &[Word], name: &[String]) -> Option<u32> {
    name_cost(words, name).map(|(typed, extra)| typed + extra)
}

/// The best of the names, one line for each language.
fn stop_cost(words: &[Word], hinted: Option<&Hinted>, stop: &Stop, names: &str) -> Option<u32> {
    let cost = |name: &str| {
        let name = name_words(name);
        match hinted {
            Some(hinted) => hinted.cost(words, &name, stop.kinds),
            None => cost_as_typed(words, &name),
        }
    };
    names.split('\n').filter_map(cost).min()
}

/// Stations, and stops without one, whose name holds every word. Best first.
pub fn search_stops(
    timetable: &Timetable,
    query: &str,
    near: Option<(f64, f64)>,
    limit: usize,
) -> Vec<StopHit> {
    let words = parse_query(query);
    if words.is_empty() {
        return Vec::new();
    }
    let hinted = Hinted::new(&words);
    let stops = timetable.stops.iter().enumerate();
    let mut hits: Vec<StopHit> = stops
        .filter(|(_, s)| s.parent == NONE)
        .filter_map(|(index, stop)| {
            let names = timetable.search_names.get(index as u32);
            let cost = stop_cost(&words, hinted.as_ref(), stop, names)?;
            let away = near.map_or(0, |(lat, lon)| {
                super::query::distance_cost(distance(lat, lon, stop.lat(), stop.lon()))
            });
            Some(StopHit { stop: index as u32, cost: cost + away })
        })
        .collect();
    hits.sort_by_cached_key(|h| (h.cost, timetable.importance(h.stop), h.stop));
    hits.truncate(limit);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_are_found_by_words_in_any_order() {
        let t = crate::testing::line_timetable();
        let names = |query: &str, near| -> Vec<&str> {
            let hits = search_stops(&t, query, near, 9).into_iter();
            hits.map(|h| t.text(t.stops[h.stop as usize].name)).collect()
        };
        assert_eq!(names("gare namur", None), ["Namur Gare"]);
        assert_eq!(names("namur hopi", None), ["Namur Hôpital"]);
        assert_eq!(names("namur citadele", None), ["Namur Citadelle"]);
        assert!(names("namur zoo", None).is_empty() && names("", None).is_empty());
        assert!(names("de", None).is_empty(), "a small word alone matches nothing");
        assert_eq!(names("namur", Some((50.05, 4.02)))[0], "Namur Hôpital");
        assert_eq!(names("namur", None).len(), 6, "stations only");
    }
}
