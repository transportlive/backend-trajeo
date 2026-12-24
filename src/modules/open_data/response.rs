//! A dataset as described to the public.

use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dataset {
    pub id: String,
    /// Stable name of this kind of dataset, for apps with their own texts.
    pub kind: &'static str,
    pub title: String,
    pub period: String,
    pub format: &'static str,
    pub bytes: u64,
    pub updated_at: i64,
    pub url: String,
    pub license: &'static str,
    pub attribution: String,
    pub method: &'static str,
}
