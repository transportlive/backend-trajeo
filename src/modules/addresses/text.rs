//! Folding, abbreviations, house numbers and word distance.

/// Lower case ASCII words without accents. Punctuation and apostrophes separate words.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'a'..='z' | '0'..='9' => out.push(c),
            'à'..='å' => out.push('a'),
            'ç' => out.push('c'),
            'è'..='ë' => out.push('e'),
            'ì'..='ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ò'..='ö' | 'ø' => out.push('o'),
            'ù'..='ü' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            // Combining accents of decomposed text belong to the letter before.
            '\u{300}'..='\u{36f}' => {}
            _ if out.is_empty() || out.ends_with(' ') => {}
            _ => out.push(' '),
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// Words that carry almost no information. Missing or extra ones cost little.
pub fn is_filler(word: &str) -> bool {
    matches!(
        word,
        "a" | "au"
            | "aux"
            | "d"
            | "de"
            | "der"
            | "des"
            | "die"
            | "du"
            | "en"
            | "et"
            | "l"
            | "la"
            | "le"
            | "les"
            | "van"
            | "zum"
            | "zur"
            | "am"
            | "im"
    )
}

/// Generic street words: people often swap or omit them.
pub fn is_street_type(word: &str) -> bool {
    matches!(
        word,
        "rue"
            | "avenue"
            | "boulevard"
            | "chaussee"
            | "place"
            | "chemin"
            | "route"
            | "allee"
            | "ruelle"
            | "impasse"
            | "clos"
            | "sentier"
            | "drive"
            | "dreve"
            | "square"
            | "quai"
            | "voie"
            | "strasse"
            | "weg"
    )
}

/// Expansions valid in names and in queries alike.
fn expand(word: &str) -> Option<&'static str> {
    Some(match word {
        "st" => "saint",
        "ste" => "sainte",
        "sts" => "saints",
        "dr" => "docteur",
        "prof" => "professeur",
        "gal" => "general",
        "cdt" | "cmdt" => "commandant",
        "mgr" => "monseigneur",
        "str" => "strasse",
        "av" | "ave" => "avenue",
        "bd" | "bld" | "blvd" | "bvd" | "boul" => "boulevard",
        "chee" | "chaus" | "chss" => "chaussee",
        "rte" => "route",
        "imp" => "impasse",
        "sq" => "square",
        _ => return None,
    })
}

/// Words of a name as they are indexed.
pub fn name_words(name: &str) -> Vec<String> {
    let folded = fold(name);
    folded.split(' ').filter(|w| !w.is_empty()).map(|w| expand(w).unwrap_or(w).to_owned()).collect()
}

/// All readings of a word in a query. The typed form stays first, since "st" can
/// also be the start of "station".
fn readings(word: &str) -> Vec<String> {
    let mut all = vec![word.to_owned()];
    all.extend(expand(word).map(str::to_owned));
    let extra: &[&str] = match word {
        "r" => &["rue"],
        "pl" => &["place"],
        "ch" => &["chaussee", "chemin"],
        "che" => &["chemin"],
        "all" => &["allee"],
        "res" => &["residence"],
        "gen" => &["general"],
        "q" => &["quai"],
        _ => &[],
    };
    all.extend(extra.iter().map(|w| (*w).to_owned()));
    all
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct House {
    pub number: u16,
    /// Folded, without separators at the ends: "a", "bis", "257".
    pub suffix: String,
}

/// Splits "12A", "255/257" or "84". `None` when it is not a house number.
pub fn parse_house(text: &str) -> Option<House> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let number = text.get(..digits)?.parse().ok().filter(|n| *n > 0)?;
    Some(House { number, suffix: fold(&text[digits..]) })
}

/// Suffixes accepted inside a query, so that "4-Bras" is not house 4 "bras".
fn is_house_suffix(suffix: &str) -> bool {
    let letters = suffix.bytes().take_while(u8::is_ascii_alphabetic).count();
    matches!(suffix, "bis" | "ter" | "quater")
        || (letters <= 1
            && suffix.len() <= 5
            && suffix[letters..].bytes().all(|b| b.is_ascii_digit() || b == b' '))
}

#[derive(Clone, Debug)]
pub struct Word {
    pub readings: Vec<String>,
    /// Set when the word can also be the house number.
    pub house: Option<House>,
    pub filler: bool,
    pub street_type: bool,
}

impl Word {
    pub fn new(text: &str, house: Option<House>) -> Self {
        let readings = readings(text);
        Self {
            filler: is_filler(text),
            street_type: readings.iter().any(|r| is_street_type(r)),
            readings,
            house,
        }
    }

    pub fn is_content(&self) -> bool {
        !self.filler && !self.street_type
    }
}

const MAX_QUERY_CHARS: usize = 120;
const MAX_WORDS: usize = 10;

/// Words of a query. The house number may be anywhere; box numbers are dropped.
pub fn parse_query(query: &str) -> Vec<Word> {
    let query: String = query.chars().take(MAX_QUERY_CHARS).collect();
    let mut raw: Vec<(String, Option<House>)> = Vec::new();
    for chunk in
        query.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '°' | 'º' | '(' | ')'))
    {
        let chunk = chunk.trim_matches(|c: char| !c.is_alphanumeric());
        match parse_house(chunk) {
            Some(house) if is_house_suffix(&house.suffix) => {
                raw.push((fold(chunk).replace(' ', ""), Some(house)))
            }
            _ => raw.extend(
                fold(chunk)
                    .split(' ')
                    .filter(|w| !w.is_empty())
                    .map(|w| (w.to_owned(), parse_house(w).filter(|h| is_house_suffix(&h.suffix)))),
            ),
        }
    }

    let mut words: Vec<Word> = Vec::new();
    let mut i = 0;
    while i < raw.len() && words.len() < MAX_WORDS {
        let (text, house) = &raw[i];
        let next_is_number = raw.get(i + 1).is_some_and(|n| n.1.is_some());
        let is_last = i + 1 == raw.len();
        i += 1;
        match text.as_str() {
            "belgique" | "belgie" | "belgien" | "belgium" if raw.len() > 1 => continue,
            "n" | "no" | "nr" | "num" | "numero" if next_is_number => continue,
            "bte" | "boite" | "box" if next_is_number => {
                i += 1;
                continue;
            }
            t if t
                .strip_prefix("bte")
                .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit())) =>
            {
                continue;
            }
            // Country prefix of a postal code: "B-5000".
            "b" if next_is_number
                && raw[i].0.len() == 4
                && words.last().is_none_or(|w| w.house.is_none()) =>
            {
                continue;
            }
            _ => {}
        }
        // "12 b" and "12 bis" written apart. "a", "d" and "l" are also small words.
        if let Some(House { suffix, .. }) = words.last_mut().and_then(|w| w.house.as_mut())
            && suffix.is_empty()
            && (matches!(text.as_str(), "bis" | "ter")
                || (text.len() == 1
                    && text.as_bytes()[0].is_ascii_alphabetic()
                    && (is_last || !matches!(text.as_str(), "a" | "d" | "l" | "r"))))
        {
            suffix.clone_from(text);
            continue;
        }
        words.push(Word::new(text, house.clone()));
    }
    words
}

/// Costs are in tenths of a small step, so that they add up as integers.
pub const TYPO_COST: u16 = 140;

/// Which letters occur, to discard far words before computing a distance.
pub fn letters(word: &str) -> u64 {
    word.bytes().fold(0, |mask, b| {
        mask | 1 << (if b.is_ascii_digit() { b - b'0' + 26 } else { (b - b'a') & 31 })
    })
}

pub fn allowed_typos(word: &str) -> usize {
    match word.len() {
        _ if word.bytes().any(|b| b.is_ascii_digit()) => 0,
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// How far `typed` is from the indexed `word`. `open` means the user may still be
/// typing it, so the start of a word is a good match.
pub fn word_cost(typed: &str, word: &str, open: bool) -> Option<u16> {
    if typed == word {
        return Some(0);
    }
    if word.starts_with(typed) {
        let missing = (word.len() - typed.len()).min(8) as u16;
        if open {
            return Some(20 + 3 * missing);
        }
        if typed.len() >= 3 && !typed.as_bytes()[0].is_ascii_digit() {
            return Some(80 + 5 * missing);
        }
    }
    let allowed = allowed_typos(typed);
    if allowed == 0
        || word.len() + allowed < typed.len()
        || (!open && word.len() > typed.len() + allowed)
    {
        return None;
    }
    let (whole, start) = distances(typed.as_bytes(), word.as_bytes());
    let cost = |edits: usize, extra: u16| {
        let first = if typed.as_bytes()[0] == word.as_bytes()[0] { 0 } else { 30 };
        (edits <= allowed).then(|| TYPO_COST + 110 * (edits as u16 - 1) + first + extra)
    };
    let open_cost = if open { cost(start.max(1), 30) } else { None };
    [cost(whole.max(1), 0), open_cost].into_iter().flatten().min()
}

/// Edits (insert, delete, replace, swap of neighbours) to the whole word and to
/// its closest start.
fn distances(a: &[u8], b: &[u8]) -> (usize, usize) {
    const MAX: usize = 40;
    let (a, b) = (&a[..a.len().min(MAX)], &b[..b.len().min(MAX)]);
    let mut before = [0u8; MAX + 1];
    let mut above: [u8; MAX + 1] = std::array::from_fn(|j| j as u8);
    for i in 1..=a.len() {
        let mut row = [0u8; MAX + 1];
        row[0] = i as u8;
        for j in 1..=b.len() {
            let mut best = (above[j - 1] + u8::from(a[i - 1] != b[j - 1]))
                .min(above[j] + 1)
                .min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(before[j - 2] + 1);
            }
            row[j] = best;
        }
        before = above;
        above = row;
    }
    let start = above[..=b.len()].iter().min().copied().unwrap_or(0);
    (above[b.len()].into(), start.into())
}
