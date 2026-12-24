//! Addresses of the pages: `/fr/arret/namur-gare-1a2b3c4d`.
//!
//! The end of the last part is a key made from the id of the operator; the
//! rest is for people. When a name changes, the key still finds the page, which
//! sends to its new address.

use super::model::Language;
use crate::core::text::normalize;
use crate::timetable::naming::hash64;

/// Enough for forty thousand names: one chance in a thousand that two meet.
const KEY_BITS: u32 = 40;
const DIGITS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
const KEY_LENGTH: usize = KEY_BITS as usize / 5;
const MAX_SLUG: usize = 70;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Place,
    Line,
}

pub fn key(kind: Kind, id: &str) -> u64 {
    let family = if kind == Kind::Place { "place" } else { "line" };
    hash64(format!("{family} {id}").as_bytes()) >> (64 - KEY_BITS)
}

fn write_key(key: u64) -> String {
    let digit = |at: usize| DIGITS[(key >> (5 * (KEY_LENGTH - 1 - at))) as usize & 31];
    (0..KEY_LENGTH).map(|at| char::from(digit(at))).collect()
}

fn read_key(text: &str) -> Option<u64> {
    let digit = |b: u8| DIGITS.iter().position(|d| *d == b).map(|p| p as u64);
    (text.len() == KEY_LENGTH)
        .then(|| text.bytes().try_fold(0, |key, b| Some(key << 5 | digit(b)?)))
        .flatten()
}

/// Lower-case words joined by hyphens; ASCII only, may be empty.
pub fn slug(text: &str) -> String {
    let name = normalize(text);
    let mut out = String::new();
    for word in name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        if !out.is_empty() && out.len() + word.len() >= MAX_SLUG {
            break;
        }
        if !out.is_empty() {
            out.push('-');
        }
        out.extend(word.chars().take(MAX_SLUG));
    }
    out
}

pub fn with_key(slug: &str, key: u64) -> String {
    let key = write_key(key);
    if slug.is_empty() { key } else { format!("{slug}-{key}") }
}

/// The readable part and the key.
pub fn split_key(text: &str) -> Option<(&str, u64)> {
    let (slug, key) = text.rsplit_once('-').unwrap_or(("", text));
    Some((slug, read_key(key)?))
}

pub fn place(language: Language, tail: &str) -> String {
    format!("/{}/{}/{tail}", language.code(), language.of("arret", "halte", "stop"))
}

pub fn line(language: Language, tail: &str) -> String {
    format!("/{}/{}/{tail}", language.code(), language.of("ligne", "lijn", "line"))
}

pub fn town(language: Language, slug: &str) -> String {
    format!("/{}/{}/{slug}", language.code(), language.of("ville", "stad", "city"))
}

pub fn carrier(language: Language, slug: &str) -> String {
    let word = language.of("transporteur", "vervoerder", "carrier");
    format!("/{}/{word}/{slug}", language.code())
}

/// All the lines of a carrier.
pub fn carrier_lines(language: Language, slug: &str) -> String {
    format!("{}/{}", carrier(language, slug), language.of("lignes", "lijnen", "lines"))
}

/// Its stops whose name begins with a letter; `0` = with anything else.
pub fn carrier_stops(language: Language, slug: &str, letter: char) -> String {
    let word = language.of("arrets", "haltes", "stops");
    format!("{}/{word}-{letter}", carrier(language, slug))
}

/// First letter of a name, as in the addresses.
pub fn initial(name: &str) -> char {
    normalize(name).chars().next().filter(char::is_ascii_lowercase).unwrap_or('0')
}

/// Address inside the app.
pub fn app(kind: Kind, id: &str) -> String {
    let screen = if kind == Kind::Place { "stop" } else { "line" };
    format!("/{screen}/{}", super::escape::segment(id))
}
