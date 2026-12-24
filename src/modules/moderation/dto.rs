//! Decisions about photos and notices.

use serde::Deserialize;

use crate::core::http::{ApiError, ApiResult};
use crate::modules::photos::images::Area;
use crate::modules::photos::model::PhotoStatus;

fn check_reason(reason: &str) -> ApiResult<()> {
    if reason.trim().is_empty() || reason.chars().count() > 1_000 {
        return Err(ApiError::bad_request("reason must have 1 to 1000 characters"));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum PhotoDecision {
    Approve,
    Reject,
}

#[derive(Deserialize)]
pub struct PhotoDecisionBody {
    decision: PhotoDecision,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub blur: Vec<Area>,
}

impl PhotoDecisionBody {
    /// The status that the photo gets.
    pub fn check(&self) -> ApiResult<PhotoStatus> {
        if self.blur.len() > 50 || !self.blur.iter().all(Area::is_valid) {
            return Err(ApiError::bad_request("blur areas are fractions between 0 and 1"));
        }
        match self.decision {
            PhotoDecision::Approve => Ok(PhotoStatus::Approved),
            PhotoDecision::Reject => {
                // The author is always told why (DSA article 17).
                check_reason(&self.reason)?;
                Ok(PhotoStatus::Rejected)
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum NoticeDecision {
    Remove,
    Keep,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeDecisionBody {
    decision: NoticeDecision,
    pub reason: String,
    /// Gives the same answer to every open notice about this photo. Always the
    /// case when the photo is removed.
    #[serde(default)]
    pub whole_photo: bool,
}

impl NoticeDecisionBody {
    pub fn check(&self) -> ApiResult<()> {
        check_reason(&self.reason)
    }

    pub fn removes(&self) -> bool {
        matches!(self.decision, NoticeDecision::Remove)
    }
}
