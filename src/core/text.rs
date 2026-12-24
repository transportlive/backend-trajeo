//! Names as people type them: without accents, and with mistakes.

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
