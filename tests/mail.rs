//! The e-mails on their way: encryption, refusals, cuts, limits, and what is kept.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::{Duration, Instant};

use axum::http::Method;
use bus_backend::core::clock::{Clock, real_now};
use bus_backend::modules::accounts::model::Kind;
use bus_backend::modules::mail::service::Pass;
use common::mail_server::{MailServer, Mood};
use common::people::{person, why};
use common::{Bench, now};
use lettre::message::header::{Headers, Subject};
use serde_json::{Value, json};

fn count(bench: &Bench, sql: &str) -> i64 {
    let db = rusqlite::Connection::open(bench.dir.path().join("bus.db")).unwrap();
    db.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn waiting(bench: &Bench) -> i64 {
    count(bench, "SELECT COUNT(*) FROM mails")
}

/// As if the time of the next attempt had come.
fn hurry(bench: &Bench) {
    bench.sql("UPDATE mails SET next_at = 0", []);
}

#[tokio::test]
async fn a_message_leaves_encrypted_in_two_forms_without_anything_remote() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    bench.register("ann").await;
    let [mail] = &server.deliver(&bench).await[..] else { panic!("one message") };
    assert_eq!(mail.to, "ann@example.org");
    assert_eq!(mail.header("From"), "Trajeo <noreply@trajeo.example>");
    assert_eq!(mail.header("Reply-To"), "contact@trajeo.example");
    assert_eq!(mail.header("Subject"), "Confirmez votre adresse");
    assert_eq!(mail.header("Auto-Submitted"), "auto-generated");
    assert!(mail.header("Message-ID").ends_with("@trajeo.example>"), "{}", mail.head());
    assert!(!mail.header("Date").is_empty());
    let (text, html) = (mail.text(), mail.html());
    let link = format!("https://trajeo.example/account/confirm#{}", mail.secret());
    assert!(text.contains(&link) && html.contains(&format!("href=\"{link}\"")));
    for remote in ["<img", "src=", "url(", "<link", "<script", "@import"] {
        assert!(!html.contains(remote), "{remote}");
    }
    assert_eq!(html.matches("http").count(), 2, "the link, and the same in letters");
    assert_eq!(waiting(&bench), 0, "nothing stays once it left");
    let everything = std::fs::read(bench.dir.path().join("bus.db")).unwrap();
    let secret = mail.secret();
    assert!(!everything.windows(secret.len()).any(|w| w == secret.as_bytes()));
}

#[tokio::test]
async fn starttls_works_and_nothing_goes_without_it() {
    let server = MailServer::start(false).await;
    let bench = server.bench_with(&[("SMTP_SECURITY", "starttls")]);
    bench.register("ann").await;
    server.is(Mood::InClear);
    assert_eq!(server.pass(&bench).await, Pass::Down);
    server.is(Mood::Kind);
    assert_eq!(server.deliver(&bench).await.len(), 1);
    let clear = server.said_in_clear();
    assert!(
        clear.iter().all(|line| line.starts_with("EHLO") || line == "STARTTLS" || line == "QUIT"),
        "{clear:?}"
    );
}

#[tokio::test]
async fn a_certificate_of_somebody_else_is_refused() {
    let (server, other) = (MailServer::start(true).await, MailServer::start(true).await);
    let authority = other.dir.path().join("ca.pem");
    let bench = server.bench_with(&[("SMTP_CA_FILE", authority.to_str().unwrap())]);
    bench.register("ann").await;
    assert_eq!(server.pass(&bench).await, Pass::Down);
    assert!(server.received().is_empty());
    assert_eq!(waiting(&bench), 1);
}

#[tokio::test]
async fn a_server_that_is_away_costs_no_attempt() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    for name in ["ann", "bob"] {
        bench.register(name).await;
    }
    server.is(Mood::WrongPassword);
    assert_eq!(server.pass(&bench).await, Pass::Down);
    assert_eq!(server.connections(), 1, "the others do not knock at the same door");
    assert_eq!(count(&bench, "SELECT SUM(attempts) FROM mails"), 0);
    assert_eq!(count(&bench, "SELECT COUNT(*) FROM mail_sendings"), 0);
    server.is(Mood::Kind);
    assert_eq!(server.deliver(&bench).await.len(), 2);
    server.stop();
    tokio::task::yield_now().await;
    bench.register("cat").await;
    assert_eq!(server.pass(&bench).await, Pass::Down);
    assert_eq!(waiting(&bench), 1);
}

#[tokio::test]
async fn a_refusal_ends_a_message_and_a_later_puts_it_off() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    bench.register("ann").await;
    server.is(Mood::Refuses);
    server.pass(&bench).await;
    assert_eq!(waiting(&bench), 0);
    bench.register("bob").await;
    server.is(Mood::Busy);
    server.pass(&bench).await;
    let before = server.connections();
    server.pass(&bench).await;
    assert_eq!(server.connections(), before, "not at once");
    for _ in 0..10 {
        hurry(&bench);
        server.pass(&bench).await;
    }
    assert_eq!(server.connections() - before, 5, "six attempts in all");
    assert_eq!(waiting(&bench), 0);
    assert_eq!(count(&bench, "SELECT COUNT(*) FROM mail_sendings"), 0, "none left");
}

/// The message may have arrived each time: few copies, and the same identifier.
#[tokio::test]
async fn cuts_make_no_storm_of_copies() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let root = person(&bench, "adam", Kind::Admin).await;
    server.deliver(&bench).await;
    let bob = person(&bench, "bob", Kind::User).await;
    server.deliver(&bench).await;
    let path = format!("/v1/admin/accounts/{}/suspension", bob.id);
    bench.call(Method::PUT, &path, Some(&root.token), Some(why("adam"))).await.expect(200);
    server.is(Mood::CutsAfterMessage);
    for _ in 0..10 {
        server.pass(&bench).await;
        hurry(&bench);
    }
    let copies = server.take();
    assert_eq!(copies.len(), 3);
    assert!(copies.iter().all(|c| c.header("Message-ID") == copies[0].header("Message-ID")));
    assert_eq!(waiting(&bench), 0);
    // Cut before the message: the same prudence, and nothing arrived.
    bench.register("cat").await;
    server.is(Mood::CutsAtRecipient);
    server.pass(&bench).await;
    assert_eq!((server.take().len(), waiting(&bench)), (0, 1));
}

#[tokio::test]
async fn a_stop_in_the_middle_of_a_sending_loses_nothing() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    bench.register("ann").await;
    server.is(Mood::HangsAfterMessage);
    let app = bench.app.clone();
    let task = tokio::spawn(async move {
        let _ = bus_backend::modules::mail::service::send_due(&app).await;
    });
    while server.received().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    task.abort();
    server.is(Mood::Kind);
    // The next start opens the same file.
    let path = bench.dir.path().join("bus.db");
    let store = bus_backend::core::database::Database::open(&path).unwrap();
    store.open_mail(true).unwrap();
    assert_eq!(waiting(&bench), 1);
    assert_eq!(server.pass(&bench).await, Pass::Empty, "not before the end of the lease");
    assert_eq!(server.received().len(), 1);
    bench.sql("UPDATE mails SET next_at = next_at - 601", []);
    bench.sql("UPDATE mail_sendings SET at = at - 601", []);
    server.pass(&bench).await;
    let all = server.take();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].header("Message-ID"), all[1].header("Message-ID"));
    assert_eq!(waiting(&bench), 0);
    // The first copy still opens: whichever is read works.
    let session = bench
        .post(
            "/v1/auth/login",
            json!({"email": "ann@example.org",
        "password": common::passphrase("ann")}),
        )
        .await
        .expect(200);
    let token = session["accessToken"].as_str().unwrap();
    let body = json!({"token": all[0].secret()});
    let user = bench.post_as(token, "/v1/me/email/verify", body).await.expect(200);
    assert_eq!(user["emailVerified"], true);
}

/// A mail server that never answers holds back neither a request nor the task for ever.
#[tokio::test]
async fn a_silent_server_slows_nobody() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    bench.register("ann").await;
    server.is(Mood::Silent);
    let app = bench.app.clone();
    let start = Instant::now();
    let task =
        tokio::spawn(
            async move { bus_backend::modules::mail::service::send_due(&app).await.unwrap() },
        );
    while server.connections() == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let asked = Instant::now();
    let body = json!({"email": "ann@example.org"});
    bench.post("/v1/auth/password/forgotten", body).await.expect(202);
    assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
    assert_eq!(task.await.unwrap(), Pass::Down);
    assert!(start.elapsed() < Duration::from_secs(40), "{:?}", start.elapsed());
}

#[tokio::test]
async fn the_limit_of_the_day_keeps_room_for_forgotten_passwords() {
    let server = MailServer::start(true).await;
    let bench = server.bench_with(&[("MAIL_DAILY_LIMIT", "10")]);
    for n in 0..8 {
        bench.register(&format!("person{n}")).await;
    }
    assert_eq!(server.pass(&bench).await, Pass::Full);
    assert_eq!(server.take().len(), 3, "first links have their share");
    // Two of them proved their address: the crowd that did not leaves them room.
    bench.sql("UPDATE users SET email_verified_at = 1 WHERE display_name >= 'person6'", []);
    for n in 0..8 {
        let body = json!({"email": format!("person{n}@example.org")});
        bench.post("/v1/auth/password/forgotten", body).await.expect(202);
    }
    server.pass(&bench).await;
    let links = server.take();
    let to: Vec<_> = links.iter().map(|m| m.to.as_str()).collect();
    assert_eq!(to.len(), 4, "{to:?}");
    assert!(to.contains(&"person6@example.org"));
    assert!(links.iter().all(|m| m.header("Subject") == "Choisir un nouveau mot de passe"));
    // A day later.
    bench.sql("UPDATE mail_sendings SET at = at - 86401", []);
    server.pass(&bench).await;
    assert_eq!(server.take().len(), 3);
}

/// The scenario of the review: one account that changes its address again and again, then
/// many accounts that all forget their password. Limits as in production.
#[tokio::test]
async fn nobody_stops_the_e_mails_of_the_others() {
    let server = MailServer::start(true).await;
    let bench = server.bench_with(&[("RATE_FACTOR", "1"), ("TRUSTED_PROXIES", "1")]);
    let from = |ip: String, method: Method, path: &str, token: Option<String>, body: Value| {
        let mut request = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-forwarded-for", ip);
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        bench.send(request.body(axum::body::Body::from(body.to_string())).unwrap())
    };
    let register = |name: String, ip: String| {
        from(ip, Method::POST, "/v1/auth/register", None, common::registration(&name))
    };
    let token = |session: &Value| session["accessToken"].as_str().unwrap().to_owned();
    let ann = register("ann".into(), "81.0.0.1".into()).await.expect(201);
    let first = server.deliver(&bench).await.remove(0).secret();
    let proof = json!({"token": first});
    let path = "/v1/me/email/verify";
    from("81.0.0.1".into(), Method::POST, path, Some(token(&ann)), proof).await.expect(200);

    let session = register("changer".into(), "91.180.1.1".into()).await.expect(201);
    let mut accepted = 0;
    for n in 0..20 {
        let body = json!({"email": format!("victim+{n}@example.org"),
            "currentPassword": common::passphrase("changer")});
        let ip = "91.180.1.1".to_owned();
        let answer = from(ip, Method::PATCH, "/v1/me", Some(token(&session)), body).await;
        accepted += usize::from(answer.status == 200);
        assert!(answer.status == 200 || answer.status == 429, "{}", answer.code());
        // As if the mailbox had rested: only the other limits count.
        server.pass(&bench).await;
        bench.sql("UPDATE mail_sendings SET at = at - 60", []);
    }
    assert_eq!(accepted, 3);
    let mails = server.take();
    assert_eq!(mails.iter().filter(|m| m.to.starts_with("victim")).count(), 3);
    assert_eq!(mails.len(), 3, "and nothing to the addresses that nobody proved");

    for n in 0..32 {
        register(format!("filler{n}"), format!("77.1.{n}.1")).await.expect(201);
    }
    for n in 0..32 {
        let body = json!({"email": format!("filler{n}@example.org")});
        let ip = format!("91.180.2.{}", n / 8);
        from(ip, Method::POST, "/v1/auth/password/forgotten", None, body).await.expect(202);
    }
    server.pass(&bench).await;
    server.take();
    for name in ["ann", "newcomer"] {
        let ip = "81.0.0.9".to_owned();
        if name == "newcomer" {
            register(name.into(), ip.clone()).await.expect(201);
        }
        let body = json!({"email": format!("{name}@example.org")});
        from(ip, Method::POST, "/v1/auth/password/forgotten", None, body).await.expect(202);
        server.pass(&bench).await;
        let mails = server.take();
        assert!(mails.iter().any(|m| m.text().contains("/account/reset#")), "{name}");
    }
}

/// Many accounts from one place: they are made, and only some of them are written to.
#[tokio::test]
async fn new_accounts_of_one_network_share_their_links() {
    let server = MailServer::start(true).await;
    let bench = server.bench_with(&[("RATE_FACTOR", "1")]);
    let mut last = String::new();
    for n in 0..14 {
        last = bench.register(&format!("person{n}")).await["accessToken"].as_str().unwrap().into();
    }
    assert_eq!(server.deliver(&bench).await.len(), 10);
    let again = bench.post_as(&last, "/v1/me/email/send", json!({})).await;
    assert_eq!(again.status, 429, "and it is said");
}

/// `forget_links` drops the message that is leaving, and the notice that comes next must
/// not be taken for it.
#[tokio::test]
async fn a_notice_written_during_a_sending_is_not_lost() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let root = person(&bench, "adam", Kind::Admin).await;
    server.deliver(&bench).await;
    let bob = person(&bench, "bob", Kind::User).await;
    let limit = 150;
    let taken = bench.app.store(move |s| s.take_mail(limit, real_now())).await.unwrap().0.unwrap();
    let path = format!("/v1/admin/accounts/{}/suspension", bob.id);
    bench.call(Method::PUT, &path, Some(&root.token), Some(why("adam"))).await.expect(200);
    bench.app.store(move |s| s.end_mail(taken.id)).await.unwrap();
    let mails = server.deliver(&bench).await;
    assert_eq!(mails.len(), 1);
    assert!(mails[0].text().contains("a suspendu votre compte"));
}

#[tokio::test]
async fn admins_see_how_much_of_the_day_is_used() {
    let server = MailServer::start(true).await;
    let bench = server.bench_with(&[("MAIL_DAILY_LIMIT", "10")]);
    let root = person(&bench, "adam", Kind::Admin).await;
    for n in 0..4 {
        bench.register(&format!("person{n}")).await;
    }
    server.pass(&bench).await;
    let seen = bench.get_as(&root.token, "/v1/admin/statistics?days=1").await.expect(200);
    assert_eq!(
        seen["emails"],
        json!([
            {"name": "passwords", "sent": 0, "most": 5, "isNearlyFull": false},
            {"name": "confirmations", "sent": 3, "most": 3, "isNearlyFull": true},
            {"name": "notices", "sent": 0, "most": 2, "isNearlyFull": false},
        ])
    );
    // Rather than a promise that is not kept.
    let session = bench.register("late").await;
    let token = session["accessToken"].as_str().unwrap();
    bench.sql("UPDATE mail_sendings SET at = at - 60", []);
    assert_eq!(bench.post_as(token, "/v1/me/email/send", json!({})).await.status, 503);
}

#[tokio::test]
async fn a_mailbox_is_not_flooded_whoever_asks() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    bench.register("ann").await;
    server.deliver(&bench).await;
    let mut arrived = 0;
    for _ in 0..30 {
        let body = json!({"email": "ann@example.org"});
        bench.post("/v1/auth/password/forgotten", body).await.expect(202);
        arrived += server.deliver(&bench).await.len();
        // A minute later.
        bench.sql("UPDATE mail_sendings SET at = at - 60", []);
    }
    assert_eq!(arrived, 3, "in an hour");
    for _ in 0..30 {
        let body = json!({"email": "ann@example.org"});
        bench.post("/v1/auth/password/forgotten", body).await.expect(202);
        arrived += server.deliver(&bench).await.len();
        bench.sql("UPDATE mail_sendings SET at = at - 1800", []);
    }
    assert_eq!(arrived, 5, "in a day");
}

/// What a person wrote is shown as it is: no link, no header, no markup.
#[tokio::test]
async fn words_of_people_cannot_act() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    let root = person(&bench, "adam", Kind::Admin).await;
    let bob = person(&bench, "bob", Kind::User).await;
    bench.sql("UPDATE users SET email_verified_at = 1", []);
    server.deliver(&bench).await;
    let organisation = "<a href='https://evil.example'>Ville</a> evil.example";
    let request = json!({"organisation": organisation, "position": "x y",
        "email": "a@ville.example", "reason": "Informer les habitants"});
    let asked = bench
        .call(Method::PUT, "/v1/me/administration-request", Some(&bob.token), Some(request))
        .await
        .expect(200);
    assert!(asked.is_object());
    let list = bench.get_as(&root.token, "/v1/admin/requests").await.expect(200);
    let id = list["items"][0]["requestId"].clone();
    let path = format!("/v1/admin/requests/{}", bob.id);
    let reason = "Voir https://evil.example/x\r\nBcc: victim@example.org\r\n\r\n.\r\n<b>gras</b>";
    let body = json!({"requestId": id, "decision": "refused", "answer": reason});
    let answer = bench.post_as(&root.token, &path, body).await;
    assert!(answer.status.is_success(), "{} {}", answer.status, answer.code());
    let [mail] = &server.deliver(&bench).await[..] else { panic!("one message") };
    assert_eq!(mail.to, "bob@example.org");
    let mut expected = Headers::new();
    expected.set(Subject::from("Réponse à votre demande".to_owned()));
    assert_eq!(format!("Subject: {}", mail.header("Subject")), expected.to_string().trim_end());
    assert!(!mail.head().contains("Bcc") && !mail.head().contains("evil"));
    let (text, html) = (mail.text(), mail.html());
    for form in [&text, &html] {
        assert!(!form.contains("evil.example") && !form.contains("victim@example"), "{form}");
        assert!(form.contains("evil. example"), "{form}");
    }
    assert!(!html.contains("<a ") && !html.contains("<b>"), "{html}");
    assert!(html.contains("&lt;b&gt;gras&lt;"), "{html}");
}

#[tokio::test]
async fn without_e_mails_everything_goes_on_as_before() {
    let bench = Bench::with(&[], Clock::Fixed(now()));
    let config = bench.get("/v1/config").await.expect(200);
    assert_eq!(config["mailEnabled"], false);
    let bob = person(&bench, "bob", Kind::User).await;
    assert_eq!(waiting(&bench), 0);
    let body = json!({"email": "bob@example.org"});
    let refused = bench.post("/v1/auth/password/forgotten", body).await;
    assert_eq!((refused.status.as_u16(), refused.code().as_str()), (404, "feature_disabled"));
    let refused = bench.post_as(&bob.token, "/v1/me/email/send", json!({})).await;
    assert_eq!(refused.code(), "feature_disabled");
    // Nobody can confirm an address: it is not asked for.
    let path = "/v1/me/administration-request";
    let body = Some(common::people::request());
    bench.call(Method::PUT, path, Some(&bob.token), body).await.expect(200);
}

/// What waited is dropped when the owner turns the e-mails off.
#[tokio::test]
async fn turning_e_mails_off_empties_the_queue() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    bench.register("ann").await;
    assert_eq!(waiting(&bench), 1);
    bench.app.store(|s| s.open_mail(false)).await.unwrap();
    bench.register("bob").await;
    assert_eq!(waiting(&bench), 0);
}

#[tokio::test]
async fn old_messages_links_and_counts_go_away() {
    let server = MailServer::start(true).await;
    let bench = server.bench();
    bench.register("ann").await;
    server.deliver(&bench).await;
    bench.register("bob").await;
    let later = real_now() + 86_401;
    bench.app.store(move |s| s.purge_mail(later)).await.unwrap();
    for table in ["mails", "mail_links", "mail_sendings"] {
        assert_eq!(count(&bench, &format!("SELECT COUNT(*) FROM {table}")), 0, "{table}");
    }
}
