//! A request, for the person and for the admins.

use serde::Serialize;

use super::model::{Asked, Request, State};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestView {
    organisation: String,
    position: String,
    email: String,
    reason: String,
    created_at: i64,
    state: State,
    decided_at: Option<i64>,
    answer: String,
}

impl From<Request> for RequestView {
    fn from(request: Request) -> Self {
        Self {
            organisation: request.draft.organisation,
            position: request.draft.position,
            email: request.draft.email,
            reason: request.draft.reason,
            created_at: request.created_at,
            state: request.state,
            decided_at: request.decided_at,
            answer: request.answer,
        }
    }
}

/// `null` when there is none.
#[derive(Serialize)]
pub struct OwnRequest {
    pub request: Option<RequestView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AskedView {
    /// Of the account.
    id: String,
    display_name: String,
    account_email: String,
    #[serde(flatten)]
    request: RequestView,
}

impl From<Asked> for AskedView {
    fn from(asked: Asked) -> Self {
        Self {
            id: asked.request.user_id.clone(),
            display_name: asked.display_name,
            account_email: asked.account_email,
            request: asked.request.into(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AskedList {
    pub items: Vec<AskedView>,
    pub next_cursor: Option<String>,
    /// How many wait for an answer, whatever the filter.
    pub waiting: u32,
}
