//! Accent-insensitive search on routes and stations.

use super::Timetable;
use crate::spelling::typos;

/// Lower case, no accents, single spaces instead of punctuation.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        let folded: &str = match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => "a",
            'ç' => "c",
            'é' | 'è' | 'ê' | 'ë' => "e",
            'î' | 'ï' | 'í' | 'ì' => "i",
            'ñ' => "n",
            'ô' | 'ö' | 'ó' | 'ò' | 'õ' => "o",
            'û' | 'ü' | 'ù' | 'ú' => "u",
            'ÿ' | 'ý' => "y",
            'œ' => "oe",
            'æ' => "ae",
            'ß' => "ss",
            // Combining accents of decomposed text.
            '\u{300}'..='\u{36f}' => "",
            c if c.is_alphanumeric() => {
                out.push(c);
                continue;
            }
            _ if out.ends_with(' ') || out.is_empty() => "",
            _ => " ",
        };
        out.push_str(folded);
    }
    out.truncate(out.trim_end().len());
    out
}

/// Every word must match, in any order. Lower is better; `None` = no match.
/// `tolerant` also accepts words with typing mistakes.
fn score(name: &str, words: &[&str], tolerant: bool) -> Option<u32> {
    let mut total = 0;
    for word in words {
        total += name
            .split(' ')
            .enumerate()
            .filter_map(|(i, candidate)| {
                let tier = if candidate == *word {
                    0
                } else if candidate.starts_with(word) {
                    10
                } else if word.len() >= 3 && candidate.contains(word) {
                    30
                } else {
                    40 + 20 * tolerant.then(|| typos(word, candidate)).flatten()? as u32
                };
                Some(tier + i.min(5) as u32)
            })
            .min()?;
    }
    Some(total * 100 + name.len().min(99) as u32)
}

pub struct Found {
    pub routes: Vec<u32>,
    pub stops: Vec<u32>,
}

pub fn search(timetable: &Timetable, query: &str, limit: usize) -> Found {
    let query = normalize(query);
    let words: Vec<&str> = query.split(' ').filter(|w| !w.is_empty()).take(6).collect();
    if words.is_empty() {
        return Found { routes: Vec::new(), stops: Vec::new() };
    }
    let best = |mut scored: Vec<(u32, u32)>| {
        scored.sort_unstable();
        scored.truncate(limit);
        scored.into_iter().map(|(_, index)| index).collect()
    };

    let routes_with = |tolerant| -> Vec<(u32, u32)> {
        let scored = timetable.routes.iter().enumerate().filter_map(|(index, route)| {
            let short = normalize(timetable.text(route.short_name));
            let name = format!("{short} {}", normalize(timetable.text(route.long_name)));
            // The exact line number always wins over words in the route name.
            let points = if short == query { Some(0) } else { score(&name, &words, tolerant) };
            points.map(|s| (s, index as u32))
        });
        scored.collect()
    };
    let stops_with = |tolerant| -> Vec<(u32, u32)> {
        let stops = timetable.stops.iter().enumerate();
        // Platforms are reached through their station.
        let stops = stops.filter(|(_, s)| s.is_station == 1 || s.parent == super::model::NONE);
        let scored = stops.filter_map(|(index, _)| {
            let name = timetable.search_names.get(index as u32);
            score(name, &words, tolerant).map(|s| (s, index as u32))
        });
        scored.collect()
    };
    let (mut routes, mut stops) = (routes_with(false), stops_with(false));
    // Only then: a good spelling must not be drowned in look-alikes.
    if stops.is_empty() {
        stops = stops_with(true);
        if routes.is_empty() {
            routes = routes_with(true);
        }
    }
    Found { routes: best(routes), stops: best(stops) }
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
        let names = |query: &str| -> Vec<String> {
            let found = search(&t, query, 5).stops.into_iter();
            found.map(|s| t.text(t.stops[s as usize].name).to_owned()).collect()
        };
        assert_eq!(names("NAMUR citadele"), ["NAMUR Citadelle"]);
        assert_eq!(names("nmaur hopital"), ["NAMUR Hôpital"]);
        assert!(names("namur zoo").is_empty());
    }
}
