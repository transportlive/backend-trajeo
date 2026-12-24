//! Which page an address asks for.

use super::model::Language;
use super::paths;

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Written by hand; the slug, empty for the first page.
    Fixed(String),
    Carrier(String),
    CarrierLines(String),
    CarrierStops(String, char),
    Town(String),
    Place(String, u64),
    Line(String, u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub language: Language,
    pub target: Target,
}

/// Longer than any address of ours.
const MAX_LENGTH: usize = 160;

impl Address {
    /// `path` without its first slash: `fr/arret/...`. `None` = no such form.
    pub fn parse(path: &str) -> Option<Self> {
        let is_plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-/".contains(&b);
        if path.len() > MAX_LENGTH || !path.bytes().all(is_plain) {
            return None;
        }
        let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
        let language = Language::parse(parts.first()?)?;
        let keyed = |text: &str| paths::split_key(text).map(|(slug, key)| (slug.to_owned(), key));
        let l = language;
        let target = match parts[1..] {
            [] => Target::Fixed(String::new()),
            [slug] => Target::Fixed(slug.to_owned()),
            [section, slug] if section == l.of("arret", "halte", "stop") => {
                let (slug, key) = keyed(slug)?;
                Target::Place(slug, key)
            }
            [section, slug] if section == l.of("ligne", "lijn", "line") => {
                let (slug, key) = keyed(slug)?;
                Target::Line(slug, key)
            }
            [section, slug] if section == l.of("ville", "stad", "city") => {
                Target::Town(slug.to_owned())
            }
            [section, ref rest @ ..]
                if section == l.of("transporteur", "vervoerder", "carrier") =>
            {
                match rest {
                    [slug] => Target::Carrier((*slug).to_owned()),
                    [slug, list] if *list == l.of("lignes", "lijnen", "lines") => {
                        Target::CarrierLines((*slug).to_owned())
                    }
                    [slug, list] => {
                        let letter = list.strip_prefix(l.of("arrets-", "haltes-", "stops-"))?;
                        let mut letters = letter.chars();
                        let first = letters.next().filter(|c| c.is_ascii_lowercase() || *c == '0');
                        (letters.next().is_none())
                            .then_some(Target::CarrierStops((*slug).to_owned(), first?))?
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        Some(Self { language, target })
    }
}
