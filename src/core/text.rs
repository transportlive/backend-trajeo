//! Names as people type them: without accents, and with mistakes. Texts of others
//! as they may be shown.

use std::borrow::Cow;

/// Characters that show nothing, or show the others in another order: a text must
/// be what its reader sees.
pub fn is_deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{feff}')
        // Letters and signs drawn as nothing: joiner, Hangul fillers, empty Braille.
        || matches!(c, '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{2800}')
        || matches!(c, '\u{3164}' | '\u{ffa0}')
        || ('\u{2028}'..='\u{202e}').contains(&c)
        || ('\u{2060}'..='\u{206f}').contains(&c)
        || ('\u{e0000}'..='\u{e007f}').contains(&c)
}

/// A name or a text of an operator, without these characters. Line breaks stay
/// line breaks, and other blanks are spaces: no two words are joined.
pub fn shown(text: &str) -> Cow<'_, str> {
    if !text.contains(is_deceptive) {
        return Cow::Borrowed(text);
    }
    let kept = text.replace("\r\n", "\n");
    let kept = kept.chars().filter_map(|c| match c {
        '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => Some('\n'),
        c if c.is_whitespace() => Some(' '),
        c => (!is_deceptive(c)).then_some(c),
    });
    Cow::Owned(kept.collect())
}

/// The same on a single line.
pub fn shown_line(text: &str) -> Cow<'_, str> {
    match shown(text) {
        Cow::Owned(text) => Cow::Owned(text.replace('\n', " ").trim().to_owned()),
        text => text,
    }
}

/// An address, enough to recognise one and not enough to write to it.
pub fn masked_email(email: &str) -> String {
    let Some((name, domain)) = email.split_once('@') else { return String::new() };
    let shown = (name.chars().count() / 2).min(2);
    format!("{}***@{}", name.chars().take(shown).collect::<String>(), shown_line(domain))
}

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

/// How many mistakes a word of this length may hold. None in numbers.
pub fn allowed_typos(word: &str) -> usize {
    match word.len() {
        _ if word.bytes().any(|b| b.is_ascii_digit()) => 0,
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// Mistakes between what was typed and a word or its start, which may still be
/// in progress. `None` when there are too many.
pub fn typos(typed: &str, word: &str) -> Option<usize> {
    let allowed = allowed_typos(typed);
    if allowed == 0 || word.len() + allowed < typed.len() {
        return None;
    }
    let edits = closest_start(typed.as_bytes(), word.as_bytes());
    (edits <= allowed).then_some(edits)
}

/// Fewest edits (insert, delete, replace, swap of neighbours) that turn `a`
/// into a start of `b`.
fn closest_start(a: &[u8], b: &[u8]) -> usize {
    const MAX: usize = 40;
    let (a, b) = (&a[..a.len().min(MAX)], &b[..b.len().min(MAX)]);
    let mut before = [0u8; MAX + 1];
    let mut above: [u8; MAX + 1] = std::array::from_fn(|j| j as u8);
    for i in 1..=a.len() {
        let mut row = [0u8; MAX + 1];
        row[0] = i as u8;
        for j in 1..=b.len() {
            let replaced = above[j - 1] + u8::from(a[i - 1] != b[j - 1]);
            row[j] = replaced.min(above[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        before = above;
        above = row;
    }
    above[..=b.len()].iter().min().copied().unwrap_or(0).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_show_what_they_hold() {
        assert!(matches!(shown("Li\u{e8}ge, l\u{2019}Op\u{e9}ra"), Cow::Borrowed(_)));
        assert_eq!(shown("a\r\nb\u{202e}c\u{1b}[31m\0\td\u{2028}e"), "a\nbc[31m d\ne");
        assert_eq!(masked_email("someone@town.example"), "so***@town.example");
        assert_eq!(masked_email("a@town.example"), "***@town.example");
        for c in "\u{34f}\u{115f}\u{1160}\u{2800}\u{3164}\u{ffa0}".chars() {
            assert!(is_deceptive(c), "{c:?}");
        }
        assert_eq!(shown_line("Gare\ndu \u{2066}Midi\u{200b}\n"), "Gare du Midi");
    }

    #[test]
    fn mistakes() {
        assert_eq!(typos("guilemins", "guillemins"), Some(1));
        assert_eq!(typos("guilem", "guillemins"), Some(1), "still typing");
        assert_eq!(typos("leige", "liege"), Some(1), "two letters swapped");
        assert_eq!(typos("charlroi", "charleroi"), Some(1));
        assert_eq!(typos("namur", "tournai"), None);
        assert_eq!(typos("mon", "mns"), None, "too short");
        assert_eq!(typos("e42x", "e43x"), None, "numbers are exact");
    }
}
