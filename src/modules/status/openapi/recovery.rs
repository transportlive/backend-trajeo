//! Forgotten passwords and proof of an address.

use super::Access::{Public, User};
use super::{Operation, op};

pub const RECOVERY: [Operation; 6] = [
    op("post", "/v1/auth/password/forgotten", Public, "Ask for a link by e-mail", "", "!email"),
    op("post", "/v1/auth/password/link", Public, "What a link gives", "", "!token"),
    op("post", "/v1/auth/password/reset", Public, "New password", "", "!token !newPassword"),
    op("post", "/v1/auth/password/take-back", Public, "Free an own address", "", "!token"),
    op("post", "/v1/me/email/send", User, "Send the link of the address again", "", ""),
    op("post", "/v1/me/email/verify", User, "Confirm the address", "", "!token"),
];
