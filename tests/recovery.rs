//! Forgotten passwords, the proof of an address, and what the e-mails of the admins say.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Method, Request, header};
use bus_backend::core::clock::real_now;
use bus_backend::core::time::{local_day, local_time_on};
use bus_backend::modules::accounts::model::Kind;
use bus_backend::modules::organisations::service::remind;
use common::mail_server::MailServer;
use common::people::{person, request, why};
use common::{Answer, Bench, passphrase, registration};
use serde_json::{Value, json};

const FORGOTTEN: &str = "/v1/auth/password/forgotten";
const LOOK: &str = "/v1/auth/password/link";
const RESET: &str = "/v1/auth/password/reset";
const TAKE_BACK: &str = "/v1/auth/password/take-back";
const VERIFY: &str = "/v1/me/email/verify";
const REQUEST: &str = "/v1/me/administration-request";

async fn from_device(bench: &Bench, device: &str, path: &str, body: Value) -> Answer {
    let request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-device-id", device);
    bench.send(request.body(Body::from(body.to_string())).unwrap()).await
}

async fn login(bench: &Bench, email: &str, password: &str) -> Answer {
    bench.post("/v1/auth/login", json!({"email": email, "password": password})).await
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

/// An hour later, for the counts of the mailboxes.
fn rest(bench: &Bench) {
    bench.sql("UPDATE mail_sendings SET at = at - 3601", []);
}

/// Opens the link of an e-mail as the page does. Returns the answer and the new key.
async fn open(bench: &Bench, device: Option<&str>, secret: &str) -> (Answer, String) {
    let key = bus_backend::core::random::random_token();
    let body = json!({"token": secret, "key": key});
    let answer = match device {
        Some(device) => from_device(bench, device, LOOK, body).await,
        None => bench.post(LOOK, body).await,
    };
    (answer, key)
}

/// Signs up and confirms the address.
async fn confirmed(server: &MailServer, bench: &Bench, name: &str) -> Value {
    let session = bench.register(name).await;
    let mails = server.deliver(bench).await;
    let token = text(&session["accessToken"]);
    let body = json!({"token": mails[0].secret()});
    let user = bench.post_as(&token, VERIFY, body).await.expect(200);
    assert_eq!(user["emailVerified"], true);
    session
}

/// The secret of the link for a new password.
async fn link(server: &MailServer, bench: &Bench, email: &str) -> String {
    bench.post(FORGOTTEN, json!({"email": email})).await.expect(202);
    let mails = server.deliver(bench).await;
    assert_eq!(mails.len(), 1);
    rest(bench);
    mails[0].secret()
}

#[tokio::test]
async fn a_forgotten_password_is_replaced_once() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let session = confirmed(&server, &bench, "ann").await;
    let token = text(&session["accessToken"]);
    let body = json!({"name": "script", "days": 30, "currentPassword": passphrase("ann")});
    let api = bench.post_as(&token, "/v1/me/api-tokens", body).await;
    assert!(api.status.is_success(), "{}", api.code());
    let secret = link(&server, &bench, " Ann@Example.org ").await;
    let (look, secret) = open(&bench, None, &secret).await;
    assert_eq!(look.expect(200), json!({"gives": "password"}));
    // A weak password does not use the link.
    let weak = bench.post(RESET, json!({"token": secret, "newPassword": "short"})).await;
    assert_eq!(weak.code(), "weak_password");
    let body = json!({"token": secret, "newPassword": "a brand new sentence"});
    let new = bench.post(RESET, body.clone()).await.expect(200);
    assert_eq!(new["user"]["id"], session["user"]["id"]);
    // Everything that was open is closed.
    assert_eq!(bench.get_as(&token, "/v1/me").await.status, 401);
    let old = json!({"refreshToken": session["refreshToken"]});
    assert_eq!(bench.post("/v1/auth/refresh", old).await.status, 401);
    let tokens = bench.get_as(&text(&new["accessToken"]), "/v1/me/api-tokens").await.expect(200);
    assert_eq!(tokens["items"], json!([]));
    assert_eq!(login(&bench, "ann@example.org", &passphrase("ann")).await.status, 401);
    login(&bench, "ann@example.org", "a brand new sentence").await.expect(200);
    for path in [RESET, LOOK, TAKE_BACK] {
        let mut body = body.clone();
        body["key"] = json!("k".repeat(43));
        let again = bench.post(path, body).await;
        assert_eq!((again.status.as_u16(), again.code().as_str()), (404, "link_expired"));
    }
    let [notice] = &server.deliver(&bench).await[..] else { panic!("one notice") };
    assert!(notice.text().contains("mot de passe de votre compte Trajeo vient d’être changé"));
}

#[tokio::test]
async fn a_link_used_twice_at_once_works_once() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    confirmed(&server, &bench, "ann").await;
    let secret = link(&server, &bench, "ann@example.org").await;
    let (_, secret) = open(&bench, None, &secret).await;
    let tries = (0..6).map(|n| {
        let body = json!({"token": secret, "newPassword": format!("a brand new sentence {n}")});
        bench.post(RESET, body)
    });
    let answers = futures_util::future::join_all(tries).await;
    let won: Vec<usize> = (0..6).filter(|n| answers[*n].status == 200).collect();
    assert_eq!(won.len(), 1);
    for n in 0..6 {
        let password = format!("a brand new sentence {n}");
        let status = login(&bench, "ann@example.org", &password).await.status;
        assert_eq!(status == 200, won.contains(&n));
    }
}

#[tokio::test]
async fn links_end_with_time_and_with_every_change() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let session = confirmed(&server, &bench, "ann").await;
    let token = text(&session["accessToken"]);
    let secret = link(&server, &bench, "ann@example.org").await;
    let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
    let left = |db: &rusqlite::Connection| -> i64 {
        let sql = "SELECT expires_at - unixepoch() FROM mail_links WHERE purpose = 'password'";
        db.query_row(sql, [], |row| row.get(0)).unwrap()
    };
    assert!((1_700..=1_800).contains(&left(&db)), "{}", left(&db));
    bench.sql("UPDATE mail_links SET expires_at = expires_at - 1801", []);
    assert_eq!(open(&bench, None, &secret).await.0.code(), "link_expired");
    // Another address: the link sent to the first one opens nothing.
    let secret = link(&server, &bench, "ann@example.org").await;
    let body = json!({"email": "ann@town.example", "currentPassword": passphrase("ann")});
    let user = bench.call(Method::PATCH, "/v1/me", Some(&token), Some(body)).await.expect(200);
    assert_eq!(user["emailVerified"], false, "the new one is to be proved");
    assert_eq!(open(&bench, None, &secret).await.0.code(), "link_expired");
    let mails = server.deliver(&bench).await;
    let to: Vec<_> = mails.iter().map(|m| m.to.as_str()).collect();
    assert_eq!(to, ["ann@example.org", "ann@town.example"]);
    assert!(mails[0].text().contains("une autre adresse"));
    assert!(!mails[0].text().contains("town.example"), "where to is nobody's business");
    // A suspended account gets no link.
    bench.sql("UPDATE users SET suspended_at = 1", []);
    bench.post(FORGOTTEN, json!({"email": "ann@town.example"})).await.expect(202);
    let mails = server.deliver(&bench).await;
    assert_eq!(mails.len(), 1);
    assert!(!mails[0].text().contains("https://") && mails[0].text().contains("suspendu"));
}

/// The browser keeps the address of the page, with the secret of the e-mail: it opens
/// nothing once the page was seen.
#[tokio::test]
async fn an_opened_link_is_dead_in_the_history() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    confirmed(&server, &bench, "ann").await;
    let secret = link(&server, &bench, "ann@example.org").await;
    // Not a key of its own: the secret would live on.
    for key in [secret.as_str(), "short", ""] {
        let body = json!({"token": secret, "key": key});
        assert_eq!(bench.post(LOOK, body).await.status, 400);
    }
    let (first, key) = open(&bench, None, &secret).await;
    first.expect(200);
    // The answer was lost on the way: the same page asks again.
    bench.post(LOOK, json!({"token": secret, "key": key})).await.expect(200);
    let (second, other) = open(&bench, None, &secret).await;
    assert_eq!((second.status.as_u16(), second.code().as_str()), (409, "link_opened"));
    for dead in [&secret, &other] {
        let body = json!({"token": dead, "newPassword": "a brand new sentence"});
        assert_eq!(bench.post(RESET, body.clone()).await.code(), "link_expired");
        assert_eq!(bench.post(TAKE_BACK, body).await.code(), "link_expired");
    }
    let body = json!({"token": key, "newPassword": "a brand new sentence"});
    bench.post(RESET, body).await.expect(200);
}

/// Whoever knew the old password is not let in more easily than others any more. The
/// televisions go on, and the message says it.
#[tokio::test]
async fn a_new_password_forgets_the_devices_and_leaves_the_televisions() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let token = text(&confirmed(&server, &bench, "ann").await["accessToken"]);
    let (intruder, own) = ("0123456789abcdef-intruder", "0123456789abcdef-of-ann");
    let body = json!({"email": "ann@example.org", "password": passphrase("ann")});
    from_device(&bench, intruder, "/v1/auth/login", body).await.expect(200);
    let devices = || -> i64 {
        let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
        db.query_row("SELECT COUNT(*) FROM known_devices", [], |row| row.get(0)).unwrap()
    };
    assert_eq!(devices(), 1);
    let change = json!({"currentPassword": passphrase("ann"), "newPassword": "a second sentence"});
    let request = Request::patch("/v1/me")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-device-id", own);
    bench.send(request.body(Body::from(change.to_string())).unwrap()).await.expect(200);
    assert_eq!(devices(), 1, "only the one that changed it");
    let said = server.deliver(&bench).await[0].text();
    assert!(said.contains("télévisions connectées"), "{said}");
    let body = json!({"email": "ann@example.org", "password": "a second sentence"});
    from_device(&bench, intruder, "/v1/auth/login", body).await.expect(200);
    assert_eq!(devices(), 2);
    let secret = link(&server, &bench, "ann@example.org").await;
    let (_, key) = open(&bench, None, &secret).await;
    let body = json!({"token": key, "newPassword": "a brand new sentence"});
    from_device(&bench, own, RESET, body).await.expect(200);
    assert_eq!(devices(), 1);
}

/// The same answer, the same work, and the same time.
#[tokio::test]
async fn nobody_learns_which_addresses_have_an_account() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    confirmed(&server, &bench, "ann").await;
    let mut times = [Vec::new(), Vec::new()];
    for round in 0..200 {
        for (n, email) in ["ann@example.org", "eve@example.org"].iter().enumerate() {
            let start = Instant::now();
            let answer = bench.post(FORGOTTEN, json!({"email": email})).await;
            times[n].push(start.elapsed());
            assert_eq!((answer.status.as_u16(), answer.body.len()), (202, 0), "round {round}");
        }
    }
    let median = |list: &mut Vec<Duration>| {
        list.sort();
        list[list.len() / 2].as_secs_f64()
    };
    let [known, unknown] = &mut times;
    let (known, unknown) = (median(known), median(unknown));
    println!("known {:.0} us, unknown {:.0} us", known * 1e6, unknown * 1e6);
    assert!((0.5..2.0).contains(&(known / unknown)), "{known} {unknown}");
    let mails = server.deliver(&bench).await;
    assert_eq!(mails.len(), 1, "of two hundred questions");
}

/// Strangers who ask again and again use up the count of the mailbox, not the one of a
/// device that already signed in.
#[tokio::test]
async fn strangers_do_not_shut_the_owner_out() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let device = "0123456789abcdef-of-ann";
    from_device(&bench, device, "/v1/auth/register", registration("ann")).await.expect(201);
    server.deliver(&bench).await;
    for _ in 0..8 {
        bench.post(FORGOTTEN, json!({"email": "ann@example.org"})).await.expect(202);
        server.deliver(&bench).await;
        bench.sql("UPDATE mail_sendings SET at = at - 60", []);
    }
    bench.post(FORGOTTEN, json!({"email": "ann@example.org"})).await.expect(202);
    assert!(server.deliver(&bench).await.is_empty());
    let body = json!({"email": "ann@example.org"});
    from_device(&bench, device, FORGOTTEN, body).await.expect(202);
    let mails = server.deliver(&bench).await;
    assert_eq!(mails.len(), 1);
    // The account was never confirmed, but this device made it.
    let (_, key) = open(&bench, Some(device), &mails[0].secret()).await;
    let body = json!({"token": key, "newPassword": "a brand new sentence"});
    let session = from_device(&bench, device, RESET, body).await.expect(200);
    assert_eq!(session["user"]["emailVerified"], true, "the link proves the address");
}

/// Somebody signed up with the address of Ann. She gets it back, sees nothing of the
/// account, and its maker keeps what is in it.
#[tokio::test]
async fn an_address_goes_back_to_its_owner() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let thief = bench.register("ann").await;
    let token = text(&thief["accessToken"]);
    let first = server.deliver(&bench).await.remove(0).secret();
    // Ann cannot confirm his account by accident: that takes his session.
    assert_eq!(bench.post(VERIFY, json!({"token": first})).await.status, 401);
    let secret = link(&server, &bench, "ann@example.org").await;
    let (look, secret) = open(&bench, None, &secret).await;
    assert_eq!(look.expect(200), json!({"gives": "address"}));
    let body = json!({"token": secret, "newPassword": "a brand new sentence"});
    let refused = bench.post(RESET, body).await;
    assert_eq!((refused.status.as_u16(), refused.code().as_str()), (409, "address_unproven"));
    bench.post(TAKE_BACK, json!({"token": secret})).await.expect(204);
    let mut own = registration("ann");
    own["password"] = json!("the sentence of the true ann");
    let ann = bench.post("/v1/auth/register", own).await.expect(201);
    assert_ne!(ann["user"]["id"], thief["user"]["id"]);
    // His account has no address, and never writes to anybody.
    let his = bench.get_as(&token, "/v1/me").await.expect(200);
    assert_eq!((&his["email"], &his["emailVerified"]), (&json!(""), &json!(false)));
    let export = bench.get_as(&token, "/v1/me/export").await.expect(200);
    assert_eq!(export["user"]["email"], "");
    assert_eq!(login(&bench, "ann@example.org", &passphrase("ann")).await.status, 401);
    let body =
        json!({"newPassword": "another sentence of his", "currentPassword": passphrase("ann")});
    bench.call(Method::PATCH, "/v1/me", Some(&token), Some(body)).await.expect(200);
    let to: Vec<_> = server.deliver(&bench).await.into_iter().map(|m| m.to).collect();
    assert_eq!(to, ["ann@example.org"], "only the first link of the true Ann");
    // Once confirmed, nobody takes it back any more.
    assert_eq!(bench.post(TAKE_BACK, json!({"token": secret})).await.code(), "link_expired");
}

#[tokio::test]
async fn the_link_of_an_address_is_for_its_account_only() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let ann = text(&bench.register("ann").await["accessToken"]);
    let bob = text(&bench.register("bob").await["accessToken"]);
    let mails = server.deliver(&bench).await;
    let secret = mails.iter().find(|m| m.to.starts_with("ann")).unwrap().secret();
    let body = json!({"token": secret});
    assert_eq!(bench.post_as(&bob, VERIFY, body.clone()).await.code(), "link_expired");
    let wrong = json!({"token": secret, "newPassword": "a brand new sentence"});
    assert_eq!(bench.post(RESET, wrong).await.code(), "link_expired", "nor a new password");
    for bad in ["", "x", &"é".repeat(43), &"a".repeat(43)] {
        let answer = bench.post_as(&ann, VERIFY, json!({"token": bad})).await;
        assert_eq!(answer.code(), "link_expired");
    }
    bench.post_as(&ann, VERIFY, body.clone()).await.expect(200);
    assert_eq!(bench.post_as(&ann, VERIFY, body).await.code(), "link_expired");
    let again = bench.post_as(&ann, "/v1/me/email/send", json!({})).await;
    assert_eq!(again.code(), "already_verified");
    // Asked again: the first link still works, and there is one message.
    rest(&bench);
    for _ in 0..3 {
        bench.post_as(&bob, "/v1/me/email/send", json!({})).await.expect(202);
    }
    assert_eq!(server.deliver(&bench).await.len(), 1);
    let soon = bench.post_as(&bob, "/v1/me/email/send", json!({})).await;
    assert_eq!(soon.status, 429, "one has just left");
}

#[tokio::test]
async fn each_language_has_its_texts() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let mut body = registration("ann");
    body["language"] = json!("nl");
    let session = bench.post("/v1/auth/register", body).await.expect(201);
    assert_eq!(session["user"]["language"], "nl");
    let mail = server.deliver(&bench).await.remove(0);
    assert_eq!(mail.header("Subject"), "Bevestig uw adres");
    assert!(mail.html().contains("<html lang=\"nl\">"));
    let token = text(&session["accessToken"]);
    let patch = |word: &str| {
        let body = json!({"language": word});
        bench.call(Method::PATCH, "/v1/me", Some(&token), Some(body))
    };
    assert_eq!(patch("en").await.expect(200)["language"], "en");
    assert_eq!(patch("de").await.status, 400);
    bench.post(FORGOTTEN, json!({"email": "ann@example.org"})).await.expect(202);
    let mail = server.deliver(&bench).await.remove(0);
    assert_eq!(mail.header("Subject"), "Choose a new password");
}

#[tokio::test]
async fn a_request_needs_a_confirmed_address_and_hears_its_answer() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let root = person(&bench, "adam", Kind::Admin).await;
    let bob = person(&bench, "bob", Kind::User).await;
    server.deliver(&bench).await;
    let ask = || bench.call(Method::PUT, REQUEST, Some(&bob.token), Some(request()));
    let refused = ask().await;
    assert_eq!((refused.status.as_u16(), refused.code().as_str()), (403, "email_unverified"));
    bench.sql("UPDATE users SET email_verified_at = 1 WHERE id = ?1", [&bob.id]);
    ask().await.expect(200);
    let list = bench.get_as(&root.token, "/v1/admin/requests").await.expect(200);
    let body = json!({"requestId": list["items"][0]["requestId"], "decision": "accepted",
        "currentPassword": passphrase("adam"), "answer": "Bienvenue"});
    let path = format!("/v1/admin/requests/{}", bob.id);
    let answer = bench.post_as(&root.token, &path, body).await;
    assert!(answer.status.is_success(), "{}", answer.code());
    let mail = server.deliver(&bench).await.remove(0);
    let said = mail.text();
    assert!(said.contains("acceptée") && said.contains("> Ville") && said.contains("> Bienvenue"));
}

#[tokio::test]
async fn admins_acts_are_told_with_their_reason_and_how_to_contest() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let root = person(&bench, "adam", Kind::Admin).await;
    let bob = person(&bench, "bob", Kind::User).await;
    let cat = person(&bench, "cathy", Kind::User).await;
    server.deliver(&bench).await;
    bench.sql("UPDATE users SET email_verified_at = 1 WHERE id = ?1", [&bob.id]);
    let suspension = |id: &str| format!("/v1/admin/accounts/{id}/suspension");
    let act = |method: Method, path: String| {
        let (bench, token) = (&bench, root.token.clone());
        async move { bench.call(method, &path, Some(&token), Some(why("adam"))).await }
    };
    act(Method::PUT, suspension(&bob.id)).await.expect(200);
    act(Method::PUT, suspension(&bob.id)).await.expect(200);
    let mails = server.deliver(&bench).await;
    assert_eq!(mails.len(), 1, "already suspended: nothing new");
    let said = mails[0].text();
    assert!(said.contains("> Un motif") && said.contains("contact@trajeo.example"));
    assert!(said.contains("Autorité de protection des données"));
    act(Method::DELETE, suspension(&bob.id)).await.expect(200);
    assert!(server.deliver(&bench).await[0].text().contains("réactivé"));
    act(Method::DELETE, format!("/v1/admin/accounts/{}", bob.id)).await.expect(204);
    let mails = server.deliver(&bench).await;
    assert_eq!((mails.len(), mails[0].to.as_str()), (1, "bob@example.org"));
    assert!(mails[0].text().contains("> Un motif"));
    // An address that nobody proved may be that of a stranger: no reason there.
    act(Method::PUT, suspension(&cat.id)).await.expect(200);
    let said = server.deliver(&bench).await[0].text();
    assert!(!said.contains("Un motif") && said.contains("Demandez-le"));
}

#[tokio::test]
async fn admins_hear_once_a_day_that_requests_wait() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    for (name, kind) in [("adam", Kind::Admin), ("basil", Kind::Admin), ("bob", Kind::User)] {
        person(&bench, name, kind).await;
    }
    server.deliver(&bench).await;
    // Basil never proved his address.
    bench.sql("UPDATE users SET email_verified_at = 1 WHERE display_name <> 'basil'", []);
    let today = local_day(real_now());
    let at = |hour: i8| local_time_on(today, hour);
    let tell = |time: i64| bench.app.store(move |s| remind(s, time));
    // The queue follows the real clock: without this, a message of nine o'clock would only
    // leave between nine and the evening, and the test would depend on the hour.
    let deliver = async || {
        bench.sql("UPDATE mails SET next_at = 0, expires_at = ?1", [real_now() + 3_600]);
        server.deliver(&bench).await
    };
    tell(at(9)).await.unwrap();
    assert!(deliver().await.is_empty(), "nothing waits");
    bench.sql(
        "INSERT INTO administration_requests (user_id, organisation, position, email, reason,
           created_at, state, request_id)
         SELECT id, 'Ville', 'x', 'a@b.org', 'x', 1, 'new', 'r' FROM users WHERE display_name = 'bob'",
        [],
    );
    tell(at(7)).await.unwrap();
    assert!(deliver().await.is_empty(), "too early");
    tell(at(9)).await.unwrap();
    tell(at(18)).await.unwrap();
    let mails = deliver().await;
    assert_eq!((mails.len(), mails[0].to.as_str()), (1, "adam@example.org"));
    assert!(mails[0].text().contains("Une demande") && !mails[0].text().contains("Ville"));
}

#[tokio::test]
async fn the_copy_of_the_data_has_the_state_of_the_address_and_what_waits() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let ann = person(&bench, "ann", Kind::User).await;
    let export = bench.get_as(&ann.token, "/v1/me/export").await.expect(200);
    assert_eq!(export["user"]["language"], "fr");
    assert_eq!(export["user"]["emailVerifiedAt"], Value::Null);
    assert_eq!(export["waitingEmails"][0]["kind"], "address");
    let body = json!({"currentPassword": passphrase("ann")});
    bench.call(Method::DELETE, "/v1/me", Some(&ann.token), Some(body)).await.expect(204);
    assert!(server.deliver(&bench).await.is_empty(), "what waited went with the account");
}
