//! Names come from the operators' files: nothing in them is trusted.

use std::fmt;

use serde_json::Value;

/// Text for HTML and XML, between tags or inside a quoted attribute.
pub struct Esc<'a>(pub &'a str);

/// Characters that a document may not hold, or that change how it is read.
fn is_forbidden(c: char) -> bool {
    let is_control = c.is_control() && !matches!(c, '\n' | '\t');
    // Marks that reverse the direction of what follows, and non-characters.
    let is_direction = matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    is_control || is_direction || matches!(c, '\u{fffe}' | '\u{ffff}' | '\u{feff}')
}

impl fmt::Display for Esc<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for c in self.0.chars().filter(|c| !is_forbidden(*c)) {
            match c {
                '&' => f.write_str("&amp;")?,
                '<' => f.write_str("&lt;")?,
                '>' => f.write_str("&gt;")?,
                '"' => f.write_str("&quot;")?,
                '\'' => f.write_str("&#39;")?,
                c => fmt::Write::write_char(f, c)?,
            }
        }
        Ok(())
    }
}

/// JSON for a `<script>` element: nothing in it can close the element.
pub fn script_json(value: &Value) -> String {
    let mut out = String::new();
    for c in value.to_string().chars().filter(|c| !is_forbidden(*c)) {
        match c {
            '<' | '>' | '&' | '\'' | '\u{2028}' | '\u{2029}' => {
                out += &format!("\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// One segment of a path.
pub fn segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

/// Line of a text file or of Markdown: one line, no link of its own.
pub fn plain(text: &str) -> String {
    let clean = text.chars().filter(|c| !is_forbidden(*c));
    clean.map(|c| if matches!(c, '\n' | '\t' | '[' | ']' | '<' | '>') { ' ' } else { c }).collect()
}
