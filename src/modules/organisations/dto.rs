//! The form of a request, the answer of an admin, and what is accepted in them.

use serde::Deserialize;

use super::model::{Draft, State};
use crate::core::http::extract::page_bounds;
use crate::core::http::{ApiError, ApiResult};
use crate::core::text::is_deceptive;
use crate::modules::accounts::service::clean_address;

const LINE: usize = 120;
const TEXT: usize = 1_000;

#[derive(Deserialize)]
pub struct Form {
    organisation: String,
    position: String,
    email: String,
    reason: String,
}

impl Form {
    pub fn check(self) -> ApiResult<Draft> {
        Ok(Draft {
            organisation: line("organisation", &self.organisation)?,
            position: line("position", &self.position)?,
            email: clean_address(&self.email)
                .ok_or_else(|| ApiError::invalid("invalid_field", "email: is not valid"))?,
            reason: text("reason", &self.reason)?,
        })
    }
}

/// One line, with single spaces.
fn line(name: &str, value: &str) -> ApiResult<String> {
    let words = value.split_whitespace().map(|word| word.replace(is_deceptive, ""));
    let clean = words.filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    bounded(name, clean, LINE)
}

fn text(name: &str, value: &str) -> ApiResult<String> {
    let value = value.replace("\r\n", "\n").replace('\r', "\n");
    let clean = value.replace(|c| c != '\n' && is_deceptive(c), "").trim().to_owned();
    bounded(name, clean, TEXT)
}

fn bounded(name: &str, value: String, most: usize) -> ApiResult<String> {
    let is_valid = (1..=most).contains(&value.chars().count());
    is_valid.then_some(value).ok_or_else(|| {
        ApiError::invalid("invalid_field", format!("{name}: 1 to {most} characters"))
    })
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

/// The two answers of an admin; "new" is not one.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    Accepted,
    Refused,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub decision: Choice,
    answer: Option<String>,
    /// The request that the admin read.
    pub request_id: String,
    /// Of the admin, to accept: a refusal gives nothing to anybody.
    pub current_password: Option<String>,
}

const MOST_AT_ONCE: usize = 100;

/// The same refusal for several requests.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Refusals {
    request_ids: Vec<String>,
    answer: String,
}

impl Refusals {
    pub fn check(self) -> ApiResult<(Vec<String>, String)> {
        if !(1..=MOST_AT_ONCE).contains(&self.request_ids.len()) {
            return Err(ApiError::invalid("invalid_field", "requestIds: 1 to 100 requests"));
        }
        Ok((self.request_ids, text("answer", &self.answer)?))
    }
}

impl Decision {
    /// The person reads why it is refused.
    pub fn check(&self) -> ApiResult<(State, String)> {
        let written = self.answer.as_ref().filter(|answer| !answer.trim().is_empty());
        let answer = written.map(|answer| text("answer", answer)).transpose()?;
        match (self.decision, answer) {
            (Choice::Accepted, answer) => Ok((State::Accepted, answer.unwrap_or_default())),
            (Choice::Refused, Some(answer)) => Ok((State::Refused, answer)),
            (Choice::Refused, None) => {
                Err(ApiError::invalid("invalid_field", "answer: is required"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_is_cleaned_and_bounded() {
        let form = |organisation: &str, email: &str, reason: &str| Form {
            organisation: organisation.into(),
            position: " Head of\n mobility ".into(),
            email: email.into(),
            reason: reason.into(),
        };
        let draft = form("Town\u{202e} hall", " A@Town.example ", "a\r\nb").check().unwrap();
        assert_eq!(draft.organisation, "Town hall");
        assert_eq!((draft.position.as_str(), draft.reason.as_str()), ("Head of mobility", "a\nb"));
        assert_eq!(draft.email, "a@town.example");
        for bad in [
            form("", "a@b.be", "x"),
            form(&"x".repeat(121), "a@b.be", "x"),
            form("x", "a", "x"),
            form("x", "a@b.be", "\u{200b}"),
            form("x", "a@b.be", &"é".repeat(1_001)),
        ] {
            assert!(bad.check().is_err());
        }
    }
}
