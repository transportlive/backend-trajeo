//! Televisions connected with a short code.

use super::Access::{Link, Owner, Public, User};
use super::{Operation, op};

pub const TELEVISIONS: [Operation; 6] = [
    op("post", "/v1/televisions", Public, "A code for a television without a board", "", ""),
    op("get", "/v1/televisions", Link, "Secret of the display, once the code is typed", "", ""),
    op("delete", "/v1/televisions", Link, "Let go of the board of this television", "", ""),
    op("post", "/v1/me/televisions/code", Owner, "What shows this code", "", "!code"),
    op("post", "/v1/me/boards/{id}/televisions", Owner, "Connect a television", "", "!code !name"),
    op("delete", "/v1/me/boards/{id}/televisions/{television}", User, "Disconnect one", "", ""),
];
