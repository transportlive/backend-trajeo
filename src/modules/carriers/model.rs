//! A carrier is described by its `Profile`, in `crate::carriers::model`. Here is
//! the credit that its licence asks for.

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attribution {
    pub text: String,
    pub url: &'static str,
    pub license: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dataset_date: Option<String>,
}
