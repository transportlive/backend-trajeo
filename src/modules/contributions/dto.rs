//! The form, as a browser or a program sends it, and what is accepted in it.
//!
//! The site checks the same rules in its HTML (`tools/build/form.mjs`): change
//! both, so that the server only refuses what a browser would not send.

use serde::Deserialize;

use super::model::{Change, Draft, Kind, Language, Request, Sector, Sender, Spoken, State, Wish};
use crate::core::http::extract::page_bounds;
use crate::core::http::{ApiError, ApiResult};

const NAME: usize = 80;
const ORGANISATION: usize = 120;
const EMAIL: usize = 254;
const GITHUB: usize = 39;
const TEXT: usize = 2_000;

/// A refusal, and what it is about: the page of the site shows the advice of
/// that name.
#[derive(Debug)]
pub struct Refusal {
    pub about: &'static str,
    pub error: ApiError,
}

impl Refusal {
    pub fn new(about: &'static str, error: ApiError) -> Self {
        Self { about, error }
    }

    fn field(name: &'static str, rule: &str) -> Self {
        Self::new(name, ApiError::invalid("invalid_field", format!("{name}: {rule}")))
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Form {
    kind: String,
    /// Language of the form.
    pub lang: String,
    github: String,
    wishes: Vec<String>,
    languages: Vec<String>,
    organisation: String,
    sector: String,
    contact: String,
    request: String,
    email: String,
    message: String,
    /// Hidden from people: only a robot fills it.
    leave_empty: String,
}

impl Form {
    /// The fields of a web form. A box that is ticked comes once more under the
    /// same name; what is not known is left out.
    pub fn from_fields(fields: Vec<(String, String)>) -> Self {
        let mut form = Self::default();
        for (name, value) in fields {
            match name.as_str() {
                "kind" => form.kind = value,
                "lang" => form.lang = value,
                "github" => form.github = value,
                "wishes" => form.wishes.push(value),
                "languages" => form.languages.push(value),
                "organisation" => form.organisation = value,
                "sector" => form.sector = value,
                "contact" => form.contact = value,
                "request" => form.request = value,
                "email" => form.email = value,
                "message" => form.message = value,
                "leaveEmpty" => form.leave_empty = value,
                _ => {}
            }
        }
        form
    }

    pub fn language(&self) -> Language {
        Language::parse(&self.lang).unwrap_or(Language::French)
    }

    pub fn check(self) -> Result<Draft, Refusal> {
        if !self.leave_empty.is_empty() {
            return Err(Refusal::field("leaveEmpty", "must stay empty"));
        }
        let choice = || Refusal::field("choice", "one of the values of the contract is expected");
        let sender = match Kind::parse(&self.kind).ok_or_else(choice)? {
            Kind::Person => Sender::Person {
                github: github(&self.github)?,
                wishes: choices(&self.wishes, Wish::parse, Wish::ALL).ok_or_else(choice)?,
                languages: choices(&self.languages, Spoken::parse, Spoken::ALL)
                    .ok_or_else(choice)?,
            },
            Kind::Institution => Sender::Institution {
                organisation: line("organisation", &self.organisation, ORGANISATION)?,
                sector: Sector::parse(&self.sector).ok_or_else(choice)?,
                contact: line("contact", &self.contact, NAME)?,
                request: Request::parse(&self.request).ok_or_else(choice)?,
            },
        };
        let email = email(&self.email)?;
        if email.is_none() && sender.kind() == Kind::Institution {
            return Err(Refusal::field("email", "is required"));
        }
        Ok(Draft { language: self.language(), sender, email, message: message(&self.message)? })
    }
}

/// Distinct values in the order of the contract.
fn choices<T: Copy + PartialEq>(
    words: &[String],
    parse: fn(&str) -> Option<T>,
    all: &[T],
) -> Option<Vec<T>> {
    // Longer than every value once: not from the form.
    if words.len() > all.len() {
        return None;
    }
    let chosen: Vec<T> = words.iter().map(|word| parse(word)).collect::<Option<_>>()?;
    Some(all.iter().copied().filter(|known| chosen.contains(known)).collect())
}

/// Characters that show nothing, or show the others in another order: a text must
/// be what its reader sees, on a screen as in a terminal.
fn is_deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{feff}' | '\u{61c}')
        || ('\u{2028}'..='\u{202e}').contains(&c)
        || ('\u{2060}'..='\u{206f}').contains(&c)
        || ('\u{e0000}'..='\u{e007f}').contains(&c)
}

/// One line, with single spaces.
fn line(name: &'static str, text: &str, most: usize) -> Result<String, Refusal> {
    let words = text.split_whitespace().map(|word| word.replace(is_deceptive, ""));
    let clean = words.filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    if clean.is_empty() || clean.chars().count() > most {
        return Err(Refusal::field(name, &format!("1 to {most} characters")));
    }
    Ok(clean)
}

/// A browser sends two characters for the end of a line, and counts one.
fn message(text: &str) -> Result<String, Refusal> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.replace(|c| c != '\n' && c != '\t' && is_deceptive(c), "");
    let text = text.trim();
    if text.is_empty() || text.chars().count() > TEXT {
        return Err(Refusal::field("message", &format!("1 to {TEXT} characters")));
    }
    Ok(text.to_owned())
}

/// The rule of GitHub: letters, digits, and single hyphens between them.
fn github(text: &str) -> Result<String, Refusal> {
    let name = text.trim();
    let name = name.strip_prefix('@').unwrap_or(name);
    let is_part =
        |part: &str| !part.is_empty() && part.bytes().all(|b: u8| b.is_ascii_alphanumeric());
    if name.len() > GITHUB || !name.split('-').all(is_part) {
        return Err(Refusal::field("github", "a GitHub username"));
    }
    Ok(name.to_owned())
}

/// The rule of an HTML field, with a dot in the domain. Never written to: a wrong
/// address only loses its answer.
fn email(text: &str) -> Result<Option<String>, Refusal> {
    let email = text.trim();
    if email.is_empty() {
        return Ok(None);
    }
    let is_local = |b: u8| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b);
    let is_label = |label: &str| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let (local, domain) = email.split_once('@').unwrap_or_default();
    let is_valid = email.len() <= EMAIL
        && !local.is_empty()
        && local.bytes().all(is_local)
        && domain.contains('.')
        && domain.split('.').all(is_label);
    if is_valid { Ok(Some(email.to_owned())) } else { Err(Refusal::field("email", "is not valid")) }
}

#[derive(Deserialize)]
pub struct ListFilter {
    pub state: Option<State>,
    cursor: Option<String>,
    limit: Option<u32>,
}

impl ListFilter {
    pub fn page(&self) -> ApiResult<(u32, u32)> {
        page_bounds(self.cursor.as_deref(), self.limit)
    }
}

#[derive(Deserialize)]
pub struct ChangeBody {
    state: Option<State>,
    note: Option<String>,
}

impl ChangeBody {
    pub fn check(self) -> ApiResult<Change> {
        let note = match self.note.as_deref().map(str::trim) {
            None => None,
            Some("") => Some(String::new()),
            Some(text) => Some(message(text).map_err(|_| {
                ApiError::bad_request(format!("note must have at most {TEXT} characters"))
            })?),
        };
        if self.state.is_none() && note.is_none() {
            return Err(ApiError::bad_request("state or note is expected"));
        }
        Ok(Change { state: self.state, note })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_names() {
        assert_eq!(github(" @octo-cat ").unwrap(), "octo-cat");
        assert!(github("a").is_ok() && github(&"a".repeat(39)).is_ok());
        let long = "a".repeat(40);
        for bad in ["", "-a", "a-", "a--b", "a_b", "a.b", "é", "a/b", "a b", "../x", "@@a", &long]
        {
            assert!(github(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn emails() {
        assert_eq!(email(" A.b+c@Example.org ").unwrap().as_deref(), Some("A.b+c@Example.org"));
        assert_eq!(email("  ").unwrap(), None);
        for bad in [
            "a",
            "@b.be",
            "a@b",
            "a@b..be",
            "a@-b.be",
            "a b@c.be",
            "a@b@c.be",
            "a@b.be\r\nBcc: x@y.be",
            "<a@b.be>",
            "a@b.be,c@d.be",
            "a@b.be?subject=x",
        ] {
            assert!(email(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_text_is_what_its_reader_sees() {
        assert_eq!(message("a\r\nb\u{202e}c\u{1b}[31m\0").unwrap(), "a\nbc[31m");
        assert_eq!(line("contact", " A \n B\u{200b}\u{e0041} ", 9).unwrap(), "A B");
        assert!(message(" \u{200b}\n ").is_err() && line("contact", "\u{feff}", 9).is_err());
        assert!(message(&"é\r\n".repeat(1_000)).is_ok(), "the end of a line counts for one");
        assert!(message(&"é".repeat(2_001)).is_err());
        assert!(message("👩‍💻").unwrap().contains('\u{200d}'), "part of a picture");
    }
}
