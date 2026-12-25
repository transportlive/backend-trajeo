//! Accounts of each kind.

use bus_backend::core::clock::real_now;
use bus_backend::modules::accounts::model::{Act, Acted, Kind, OPERATOR};
use serde_json::{Value, json};

use super::{Bench, passphrase};

pub fn act() -> Act {
    Act { at: real_now(), admin: OPERATOR.into(), reason: String::new() }
}

pub struct Person {
    pub id: String,
    pub token: String,
    pub refresh: String,
}

/// An account of this kind, given as the server command does, and a week old.
pub async fn person(bench: &Bench, name: &str, kind: Kind) -> Person {
    let session = bench.register(name).await;
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let id = text(&session["user"]["id"]);
    if kind != Kind::User {
        let wanted = id.clone();
        let done = bench.app.store(move |s| s.set_kind(&wanted, kind, &act())).await.unwrap();
        assert_eq!(done, Acted::Done);
    }
    bench.sql("UPDATE users SET created_at = created_at - 604800 WHERE id = ?1", [&id]);
    Person { id, token: text(&session["accessToken"]), refresh: text(&session["refreshToken"]) }
}

pub fn request() -> Value {
    json!({"organisation": "Ville", "position": "Mobilité", "email": "a@ville.example",
        "reason": "Informer les habitants"})
}

pub fn why(name: &str) -> Value {
    json!({"reason": "Un motif", "currentPassword": passphrase(name)})
}
