//! What the moderators read, and the pages of the site that answer the sender.

use serde::Serialize;

use super::model::{Contribution, Kind, Language, Request, Sector, Sender, Spoken, State, Wish};

/// Pages of the site, below its origin. They exist in its folder `content`
/// (`sent.html` and `not-sent.html`): change both.
pub fn thanks(language: Language) -> &'static str {
    match language {
        Language::French => "/participer/merci",
        Language::Dutch => "/nl/meedoen/bedankt",
        Language::English => "/en/take-part/thank-you",
    }
}

pub fn not_sent(language: Language) -> &'static str {
    match language {
        Language::French => "/participer/non-envoye",
        Language::Dutch => "/nl/meedoen/niet-verzonden",
        Language::English => "/en/take-part/not-sent",
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Received {
    pub received: bool,
}

/// A line of the list.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    id: String,
    kind: Kind,
    name: String,
    state: State,
    created_at: i64,
}

impl From<&Contribution> for Summary {
    fn from(contribution: &Contribution) -> Self {
        let sender = &contribution.draft.sender;
        Self {
            id: contribution.id.clone(),
            kind: sender.kind(),
            name: sender.name().to_owned(),
            state: contribution.state,
            created_at: contribution.created_at,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryList {
    pub items: Vec<Summary>,
    pub next_cursor: Option<String>,
    /// New requests, whatever the filter.
    pub waiting: u32,
}

#[derive(Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum Details {
    Person { github: String, wishes: Vec<Wish>, languages: Vec<Spoken> },
    Institution { organisation: String, sector: Sector, contact: String, request: Request },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Full {
    #[serde(flatten)]
    summary: Summary,
    language: Language,
    #[serde(flatten)]
    details: Details,
    email: Option<String>,
    message: String,
    decided_at: Option<i64>,
    expires_at: i64,
    note: String,
}

impl From<Contribution> for Full {
    fn from(contribution: Contribution) -> Self {
        let (summary, expires_at) = (Summary::from(&contribution), contribution.expires_at());
        let draft = contribution.draft;
        Self {
            summary,
            language: draft.language,
            details: match draft.sender {
                Sender::Person { github, wishes, languages } => {
                    Details::Person { github, wishes, languages }
                }
                Sender::Institution { organisation, sector, contact, request } => {
                    Details::Institution { organisation, sector, contact, request }
                }
            },
            email: draft.email,
            message: draft.message,
            decided_at: contribution.decided_at,
            expires_at,
            note: contribution.note,
        }
    }
}
