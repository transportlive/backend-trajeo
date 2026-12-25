//! Bodies of the endpoints. A secret never comes in an address, which logs keep.

use serde::Deserialize;

#[derive(Deserialize)]
pub struct Forgotten {
    pub email: String,
}

#[derive(Deserialize)]
pub struct LinkBody {
    pub token: String,
}

/// The page makes `key`, and uses it from then on instead of `token`.
#[derive(Deserialize)]
pub struct OpenBody {
    pub token: String,
    pub key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewPassword {
    pub token: String,
    pub new_password: String,
}

/// As `random_token` makes them.
pub fn is_token(text: &str) -> bool {
    text.len() == 43 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
