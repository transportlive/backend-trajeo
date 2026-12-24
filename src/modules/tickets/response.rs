//! The products of today.

use serde_json::{Value, json};

use super::model::Tickets;

pub fn options(tickets: &Tickets) -> Value {
    let mut body = json!(tickets);
    body["officialOnly"] = json!(true);
    body
}
