//! Names that an operator writes in capitals.

/// Written small inside a name.
const SMALL: [&str; 18] = [
    "de", "du", "des", "d", "l", "la", "le", "les", "lez", "sous", "et", "au", "aux", "sur", "en",
    "ter", "der", "aan",
];

fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().map(|c| c.to_uppercase().collect::<String>());
    first.unwrap_or_default() + &letters.as_str().to_lowercase()
}

/// Is it a word that is written small inside a name?
pub fn is_small(word: &str) -> bool {
    SMALL.contains(&word.to_lowercase().as_str())
}

/// `GARE DE L'OUEST` becomes `Gare de l'Ouest`; the acronyms stay in capitals. A
/// name that already has small letters is left as it is. Accents are never
/// guessed.
pub fn readable(name: &str, acronyms: &[&str]) -> String {
    if name.chars().any(char::is_lowercase) {
        return name.to_owned();
    }
    let mut out = String::with_capacity(name.len());
    let mut word = String::new();
    // After a separator between two names, the next word begins a name again.
    let mut begins = true;
    for letter in name.chars().chain([' ']) {
        if letter.is_alphanumeric() {
            word.push(letter);
            continue;
        }
        if !word.is_empty() {
            let small = word.to_lowercase();
            let elided = letter == '\'' && matches!(word.as_str(), "D" | "L");
            if acronyms.contains(&word.as_str()) {
                out.push_str(&word);
            } else if !begins && SMALL.contains(&small.as_str()) && (word.len() > 1 || elided) {
                out.push_str(&small);
            } else {
                out.push_str(&capitalized(&word));
            }
            begins = false;
            word.clear();
        }
        out.push(letter);
        begins |= matches!(letter, '/' | '(') || out.ends_with(" - ");
    }
    out.pop();
    out
}

/// `Gent Zuid perron 6` is platform 6 of `Gent Zuid`, `Namur Gare - Quai B (Tram)`
/// platform B of `Namur Gare`. `words` = how the operator says platform.
pub fn split_platform<'a>(name: &'a str, words: &[&str]) -> (&'a str, Option<&'a str>) {
    let is_code = |code: &str| {
        let is_number = code.contains(|c: char| c.is_ascii_digit());
        let is_letter = code.len() == 1 && code.starts_with(|c: char| c.is_ascii_uppercase());
        code.len() <= 3 && code.chars().all(char::is_alphanumeric) && (is_number || is_letter)
    };
    let without_note = match name.rsplit_once(" (") {
        Some((before, note)) if note.ends_with(')') => before,
        _ => name,
    };
    if let Some((rest, code)) = without_note.rsplit_once(' ')
        && let Some((place, word)) = rest.rsplit_once(' ')
        && is_code(code)
        && words.iter().any(|w| word.eq_ignore_ascii_case(w))
    {
        let place = place.trim_end_matches([' ', '-', '\u{2013}']);
        if !place.is_empty() {
            return (place, Some(code));
        }
    }
    (name, None)
}

#[cfg(test)]
mod tests {
    use super::split_platform;

    #[test]
    fn platforms_are_read_from_the_names() {
        let split = |name| split_platform(name, &["quai", "perron", "perron/quai"]);
        for (name, place, code) in [
            ("Gent Zuid perron 6", "Gent Zuid", "6"),
            ("Diepenbeek Universiteit Perron B12", "Diepenbeek Universiteit", "B12"),
            ("Binche SNCB \u{2013} Quai A", "Binche SNCB", "A"),
            ("Walcourt Gare Quai 2", "Walcourt Gare", "2"),
            ("Charleroi Gare Centrale - Quai 01 (M)", "Charleroi Gare Centrale", "01"),
            ("Braine Gare - Quai 10 (Av. Albert Ier)", "Braine Gare", "10"),
            ("Menen Station/SNCB - Perron/Quai 1", "Menen Station/SNCB", "1"),
        ] {
            assert_eq!(split(name), (place, Some(code)));
        }
        for whole in [
            "Antwerpen Meir",
            "Perron 3",
            "Arlon Gare - Quai Urbain",
            "Liege Quai de Rome",
            "Huy quai de Compi\u{e8}gne 50",
            "Liege Place St-Lambert (Tram)",
            "",
        ] {
            assert_eq!(split(whole), (whole, None));
        }
    }
}
