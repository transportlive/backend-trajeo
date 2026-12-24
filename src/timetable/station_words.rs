//! "Gare de Mons", "Mons SNCB", "station Bergen": the operator calls that station
//! "Mons". These words tell the kind of a stop, not its name.

use super::model::{METRO, TRAIN};

/// Small words between the others, which no name has to hold.
fn is_link(word: &str) -> bool {
    matches!(word, "de" | "du" | "des" | "d" | "van" | "of")
}

/// The kinds of stop that a word may stand for.
fn kinds_of(word: &str) -> Option<u8> {
    Some(match word {
        "gare" | "gares" | "sncb" | "nmbs" | "train" | "trains" | "trein" | "treinen"
        | "treinstation" | "spoorwegstation" | "railway" | "bahnhof" => TRAIN,
        "metro" | "metros" | "metrostation" | "subway" | "underground" => METRO,
        "station" | "stations" => TRAIN | METRO,
        _ => return None,
    })
}

/// What a query asks for when its words of kind are not part of a name.
pub struct Station {
    kinds: u8,
    /// For each word of the query, whether it belongs to the name.
    pub in_name: Vec<bool>,
}

/// How a stop answers the words of kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    /// It is such a station.
    Kind,
    /// Its name says so, like the bus stop "Mons SNCB".
    Name,
}

impl Station {
    /// `words` are in lower case and without accents. `None` when no word tells a
    /// kind, or when nothing else is left.
    pub fn asked<'a>(words: impl Iterator<Item = &'a str> + Clone) -> Option<Self> {
        let told = words.clone().filter_map(kinds_of);
        let any = told.clone().fold(0, |all, kinds| all | kinds);
        // A "station de métro" is not a train station.
        let common = told.fold(any, |all, kinds| all & kinds);
        let in_name: Vec<bool> = words.map(|w| kinds_of(w).is_none() && !is_link(w)).collect();
        let kinds = if common == 0 { any } else { common };
        (kinds != 0 && in_name.contains(&true)).then_some(Self { kinds, in_name })
    }

    /// `kinds` and `name` are those of a stop whose name holds the other words.
    pub fn answered_by<'a>(
        &self,
        kinds: u8,
        mut name: impl Iterator<Item = &'a str>,
    ) -> Option<Answer> {
        if kinds & self.kinds != 0 {
            return Some(Answer::Kind);
        }
        name.any(|w| kinds_of(w).is_some_and(|k| k & self.kinds != 0)).then_some(Answer::Name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timetable::model::BUS;

    #[test]
    fn words_of_kind_are_told_from_names() {
        let of = |query: &str| {
            let words = query.split(' ');
            let asked = Station::asked(words.clone())?;
            let name = words.zip(&asked.in_name).filter(|(_, is_name)| **is_name);
            Some((asked.kinds, name.map(|(w, _)| w).collect::<Vec<_>>().join(" ")))
        };
        assert_eq!(of("gare de mons"), Some((TRAIN, "mons".into())));
        assert_eq!(of("bergen nmbs station"), Some((TRAIN, "bergen".into())));
        assert_eq!(of("gare d ottignies"), Some((TRAIN, "ottignies".into())));
        assert_eq!(of("station rogier"), Some((TRAIN | METRO, "rogier".into())));
        assert_eq!(of("station de metro rogier"), Some((METRO, "rogier".into())));
        assert_eq!(of("gare metro midi"), Some((TRAIN | METRO, "midi".into())));
        assert_eq!(of("gare de la louviere"), Some((TRAIN, "la louviere".into())));
        for query in ["mons", "gare", "gare de", "sncb station"] {
            assert_eq!(of(query), None, "{query}");
        }
    }

    #[test]
    fn a_stop_answers_by_its_kind_or_by_its_name() {
        let asked = Station::asked("gare de mons".split(' ')).unwrap();
        assert_eq!(asked.answered_by(TRAIN, "mons".split(' ')), Some(Answer::Kind));
        assert_eq!(asked.answered_by(BUS, "mons sncb".split(' ')), Some(Answer::Name));
        assert_eq!(asked.answered_by(BUS, "mons marechal".split(' ')), None);
    }
}
