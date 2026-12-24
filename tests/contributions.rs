//! Requests to take part in the project: the form of the site, who reads them,
//! and what an attacker gets.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, header};
use bus_backend::core::clock::real_now;
use bus_backend::core::config::Config;
use bus_backend::jobs;
use bus_backend::modules::contributions::command;
use bus_backend::modules::contributions::model::{
    Change, Draft, Kept, Language, MOST_WAITING, Sender, State,
};
use common::{Answer, Bench, passphrase};
use serde_json::{Value, json};

const SITE: &str = "https://transportlive.example";
const OPEN: [(&str, &str); 2] = [("CONTRIBUTIONS_ENABLED", "true"), ("PROJECT_URL", SITE)];
const PATH: &str = "/v1/contributions";
const LIST: &str = "/v1/moderation/contributions";
const PERSON: &str = "kind=person&lang=nl&github=octo-cat&wishes=translation&wishes=code\
     &languages=nl&languages=fr&email=&message=Hallo%0D%0Aik+help&leaveEmpty=";
const DAY: i64 = 86_400;

/// What a browser sends for a page of `origin`.
async fn form(bench: &Bench, origin: Option<&str>, body: &str) -> Answer {
    let kind = "application/x-www-form-urlencoded";
    let mut request = Request::post(PATH).header(header::CONTENT_TYPE, kind);
    if let Some(origin) = origin {
        request = request.header(header::ORIGIN, origin);
    }
    bench.send(request.body(Body::from(body.to_owned())).unwrap()).await
}

/// Where the browser is sent, without the origin of the site.
#[track_caller]
fn page(answer: &Answer) -> &str {
    assert_eq!(answer.status, 303, "{}", String::from_utf8_lossy(&answer.body));
    let location = answer.headers[header::LOCATION].to_str().unwrap();
    location.strip_prefix(SITE).expect("only ever the site of the project")
}

async fn moderator(bench: &Bench) -> String {
    let session = bench.register("judge").await;
    let id = session["user"]["id"].as_str().unwrap().to_owned();
    bench.app.store(move |store| store.set_moderator(&id, true)).await.unwrap();
    session["accessToken"].as_str().unwrap().to_owned()
}

async fn waiting(bench: &Bench) -> u32 {
    bench.app.store(|store| store.waiting_contributions()).await.unwrap()
}

fn person() -> Value {
    json!({"kind": "person", "github": "octo-cat", "message": "Hello"})
}

fn with(name: &str, value: Value) -> Value {
    let mut body = person();
    body[name] = value;
    body
}

fn named(github: &str) -> Sender {
    Sender::Person { github: github.into(), wishes: vec![], languages: vec![] }
}

fn draft(text: &str) -> Draft {
    Draft { language: Language::French, sender: named("octo"), email: None, message: text.into() }
}

#[tokio::test]
async fn a_request_goes_from_the_form_to_a_moderator() {
    let bench = Bench::populated_with(&OPEN);
    let answer = form(&bench, Some(SITE), PERSON).await;
    assert_eq!(page(&answer), "/nl/meedoen/bedankt");
    assert_eq!(page(&form(&bench, Some(SITE), PERSON).await), "/nl/meedoen/bedankt");
    let judge = moderator(&bench).await;
    let list = bench.get_as(&judge, LIST).await.expect(200);
    assert_eq!((&list["waiting"], &list["nextCursor"]), (&json!(1), &Value::Null), "not twice");
    let line = &list["items"][0];
    assert_eq!((&line["kind"], &line["name"]), (&json!("person"), &json!("octo-cat")));
    assert!(line.get("message").is_none(), "a list does not show more than it needs");

    let one = format!("{LIST}/{}", line["id"].as_str().unwrap());
    let full = bench.get_as(&judge, &one).await.expect(200);
    assert_eq!(full["message"], "Hallo\nik help");
    assert_eq!(full["wishes"], json!(["code", "translation"]));
    assert_eq!(full["languages"], json!(["fr", "nl"]));
    assert_eq!((&full["email"], &full["decidedAt"]), (&Value::Null, &Value::Null));
    let created = full["createdAt"].as_i64().unwrap();
    assert_eq!(full["expiresAt"], created + 183 * DAY);

    let change = |body: Value| bench.call(Method::PATCH, &one, Some(&judge), Some(body));
    let noted = change(json!({"note": " Invited by hand "})).await.expect(200);
    assert_eq!((&noted["note"], &noted["state"]), (&json!("Invited by hand"), &json!("new")));
    let accepted = change(json!({"state": "accepted"})).await.expect(200);
    assert_eq!(accepted["note"], "Invited by hand");
    let decided = accepted["decidedAt"].as_i64().unwrap();
    assert_eq!(accepted["expiresAt"], decided + 365 * DAY);
    let list = bench.get_as(&judge, &format!("{LIST}?state=new")).await.expect(200);
    assert_eq!((&list["items"], &list["waiting"]), (&json!([]), &json!(0)));
    let list = bench.get_as(&judge, &format!("{LIST}?state=accepted")).await.expect(200);
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    for bad in [json!({}), json!({"state": "gone"}), json!({"note": "a".repeat(2_001)})] {
        change(bad).await.expect(400);
    }
    assert_eq!(change(json!({"note": ""})).await.expect(200)["note"], "");

    bench.call(Method::DELETE, &one, Some(&judge), None).await.expect(204);
    bench.call(Method::DELETE, &one, Some(&judge), None).await.expect(404);
    change(json!({"note": "late"})).await.expect(404);
    bench.get_as(&judge, &one).await.expect(404);
}

#[tokio::test]
async fn an_institution_sends_json() {
    let bench = Bench::populated_with(&OPEN);
    let body = json!({
        "kind": "institution", "lang": "fr", "organisation": "  Ville   d'Exemple ",
        "sector": "municipality", "contact": "Ada L.", "request": "audit",
        "email": "ada@example.org", "message": "Audit d'accessibilité",
    });
    assert_eq!(bench.post(PATH, body.clone()).await.expect(201), json!({"received": true}));
    let judge = moderator(&bench).await;
    let list = bench.get_as(&judge, LIST).await.expect(200);
    let id = list["items"][0]["id"].as_str().unwrap();
    let full = bench.get_as(&judge, &format!("{LIST}/{id}")).await.expect(200);
    assert_eq!(full["organisation"], "Ville d'Exemple");
    assert_eq!((&full["sector"], &full["request"]), (&json!("municipality"), &json!("audit")));
    assert!(full.get("github").is_none());
    for missing in ["organisation", "sector", "contact", "request", "email", "message"] {
        let mut body = body.clone();
        body[missing] = json!("");
        assert_eq!(bench.post(PATH, body).await.code(), "invalid_field", "{missing}");
    }
}

#[tokio::test]
async fn it_is_closed_by_default() {
    for settings in [&[][..], &OPEN[1..], &[OPEN[1], ("CONTRIBUTIONS_ENABLED", "false")]] {
        let bench = Bench::populated_with(settings);
        assert_eq!(bench.post(PATH, person()).await.code(), "feature_disabled");
        assert_eq!(form(&bench, Some(SITE), PERSON).await.status, 404);
    }
    let config = |pairs: &'static [(&str, &str)]| {
        Config::from_lookup(&|name| {
            pairs.iter().find(|(n, _)| *n == name).map(|(_, value)| (*value).to_owned())
        })
    };
    assert!(config(&OPEN).is_ok());
    assert!(config(&OPEN[..1]).is_err(), "no page to send the browser back to");
    assert!(config(&[OPEN[1], ("CONTRIBUTIONS_ENABLED", "yes")]).is_err());
}

#[tokio::test]
async fn a_refusal_says_which_field_and_nothing_else() {
    let bench = Bench::populated_with(&OPEN);
    for (change, about) in [
        ("github=octo--cat", "github"),
        ("email=a%40b", "email"),
        ("message=", "message"),
        ("message=%E2%80%8B", "message"),
        ("wishes=money", "choice"),
        ("kind=robot", "choice"),
        ("leaveEmpty=x", "leaveEmpty"),
    ] {
        let answer = form(&bench, Some(SITE), &format!("{PERSON}&{change}")).await;
        assert_eq!(page(&answer), format!("/nl/meedoen/niet-verzonden#{about}"), "{change}");
        assert!(answer.body.is_empty(), "nothing typed comes back");
    }
    // The fields of the other form do not matter.
    let both = format!("{PERSON}&organisation=&sector=&contact=&request=");
    assert_eq!(page(&form(&bench, Some(SITE), &both).await), "/nl/meedoen/bedankt");
}

#[tokio::test]
async fn the_browser_only_goes_back_to_the_site_of_the_project() {
    let bench = Bench::populated_with(&OPEN);
    for lang in ["//evil.example", "https://evil.example", "fr%0D%0ALocation:%20//evil", "", "EN"] {
        let body = format!("{PERSON}&lang={lang}&next=//evil.example&redirect=//evil.example");
        let answer = form(&bench, Some(SITE), &body).await;
        assert_eq!(page(&answer), "/participer/merci", "{lang}");
        assert_eq!(answer.headers.get_all(header::LOCATION).iter().count(), 1);
    }
    let mut request = Request::post(format!("{PATH}?next=//evil.example"))
        .header(header::HOST, "evil.example")
        .header("x-forwarded-host", "evil.example")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded; charset=UTF-8")
        .header(header::ORIGIN, SITE);
    request = request.header(header::REFERER, "https://evil.example/");
    let answer = bench.send(request.body(Body::from(PERSON)).unwrap()).await;
    assert_eq!(page(&answer), "/nl/meedoen/bedankt");
}

#[tokio::test]
async fn another_site_cannot_use_its_visitors() {
    let bench = Bench::populated_with(&OPEN);
    let other = [
        None,
        Some("null"),
        Some("https://evil.example"),
        Some("https://transportlive.example.evil.example"),
        Some("http://transportlive.example"),
        Some("https://transportlive.example:8443"),
        Some(""),
    ];
    for origin in other {
        let answer = form(&bench, origin, PERSON).await;
        assert_eq!(page(&answer), "/nl/meedoen/niet-verzonden#form", "{origin:?}");
        // A type that a page may send without asking first.
        for kind in ["text/plain", "multipart/form-data; boundary=x", "application/json"] {
            let mut request = Request::post(PATH).header(header::CONTENT_TYPE, kind);
            if let Some(origin) = origin {
                request = request.header(header::ORIGIN, origin);
            } else if kind == "application/json" {
                continue;
            }
            let request = request.body(Body::from(person().to_string())).unwrap();
            assert!(bench.send(request).await.status.is_client_error(), "{origin:?} {kind}");
        }
    }
    assert_eq!(waiting(&bench).await, 0);
}

#[tokio::test]
async fn hostile_values_are_refused_or_harmless() {
    let bench = Bench::populated_with(&OPEN);
    for (name, value) in [
        ("github", json!("../../orgs/x")),
        ("github", json!("<script>")),
        ("github", json!("a'; DROP TABLE contributions; --")),
        ("github", json!(["octo"])),
        ("email", json!("a@b.be\nBcc: all@example.org")),
        ("email", json!("javascript:alert(1)")),
        ("message", json!("a".repeat(2_001))),
        ("wishes", json!(vec!["code"; 8])),
        ("wishes", json!("code")),
        ("leaveEmpty", json!("robot")),
        ("kind", json!("Person")),
        ("kind", Value::Null),
    ] {
        let answer = bench.post(PATH, with(name, value.clone())).await;
        assert_eq!(answer.status, 400, "{name} {value}");
    }
    let heavy = with("message", json!("a".repeat(40_000)));
    assert_eq!(bench.post(PATH, heavy).await.status, 413);
    let heavy = format!("{PERSON}&x={}", "a".repeat(40_000));
    assert_eq!(page(&form(&bench, Some(SITE), &heavy).await), "/participer/non-envoye#form");
    for broken in ["%", "%FF%FE", "&&&==&", "message", "\0"] {
        let answer = form(&bench, Some(SITE), broken).await;
        assert!(page(&answer).starts_with("/participer/non-envoye#"), "{broken:?}");
    }
    let many = "wishes=code&".repeat(2_500);
    assert_eq!(
        page(&form(&bench, Some(SITE), &format!("{PERSON}&{many}")).await),
        "/nl/meedoen/niet-verzonden#choice"
    );
    assert_eq!(waiting(&bench).await, 0);

    // Kept as text: whoever shows it must not run it.
    let text = "<img src=x onerror=alert(1)> =HYPERLINK(\"x\") '; DROP TABLE users; --";
    let hidden = format!("{text}\u{202e}\u{1b}]0;x\u{7}");
    bench.post(PATH, with("message", json!(hidden))).await.expect(201);
    let kept = bench.app.store(|store| store.contributions(None, 0, 10)).await.unwrap();
    assert_eq!(kept[0].draft.message, format!("{text}]0;x"));
    // The longest message of a form: every character takes twelve bytes.
    let longest = PERSON.replace("Hallo%0D%0Aik+help", &"%F0%9F%90%9D".repeat(2_000));
    assert_eq!(page(&form(&bench, Some(SITE), &longest).await), "/nl/meedoen/bedankt");
}

#[tokio::test]
async fn one_address_then_everybody_is_limited() {
    let mut settings = OPEN.to_vec();
    settings.push(("RATE_FACTOR", "1"));
    let bench = Bench::populated_with(&settings);
    let send = async |address: String, text: String| {
        let kind = "application/x-www-form-urlencoded";
        let mut request = Request::post(PATH)
            .header(header::CONTENT_TYPE, kind)
            .header(header::ORIGIN, SITE)
            .body(Body::from(format!("kind=person&github=octo&message={text}")))
            .unwrap();
        let peer: SocketAddr = format!("{address}:4000").parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
        let answer = bench.send(request).await;
        page(&answer).to_owned()
    };
    // A mistake does not use the allowance.
    for _ in 0..10 {
        assert!(send("192.0.2.1".into(), String::new()).await.ends_with("#message"));
    }
    let mut found = Vec::new();
    for i in 0..5 {
        found.push(send("192.0.2.1".into(), i.to_string()).await);
    }
    let (thanks, later) = ("/participer/merci", "/participer/non-envoye#later");
    assert_eq!(found, [thanks, thanks, thanks, later, later]);
    let mut accepted = 3;
    for i in 0..60 {
        // Neighbours: one after the other, they get the allowance of a block.
        let answer = send(format!("198.51.100.{i}"), format!("other {i}")).await;
        accepted += u32::from(answer == thanks);
    }
    assert_eq!(accepted, 3 + 4, "one block does not use up what everybody shares");
    for i in 0..60 {
        let answer = send(format!("203.0.{i}.1"), format!("far {i}")).await;
        accepted += u32::from(answer == thanks);
    }
    assert_eq!(accepted, 30, "for everybody together");
    assert_eq!(waiting(&bench).await, 30);
    // A program is told how long to wait.
    let answer = bench.post(PATH, person()).await;
    assert_eq!(answer.status, 429);
    assert!(answer.headers.contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn too_many_waiting_requests_close_the_form() {
    let bench = Bench::populated_with(&OPEN);
    let fill = bench.app.store(|store| {
        (0..MOST_WAITING).try_for_each(|i| {
            let mut draft = draft(&i.to_string());
            draft.sender = named(&format!("octo-{i}"));
            assert_eq!(store.add_contribution(&draft, 1)?, Kept::Added);
            Ok(())
        })
    });
    fill.await.unwrap();
    assert_eq!(bench.post(PATH, person()).await.code(), "unavailable");
    assert_eq!(page(&form(&bench, Some(SITE), PERSON).await), "/nl/meedoen/niet-verzonden#later");
    let settle = bench.app.store(|store| {
        let id = store.contributions(None, 0, 1)?[0].id.clone();
        store.change_contribution(&id, &Change { state: Some(State::Refused), note: None }, "m", 2)
    });
    settle.await.unwrap();
    bench.post(PATH, person()).await.expect(201);
}

/// A flood of repeats leaves before anybody is refused, and nobody pushes out a
/// request by copying its name.
#[tokio::test]
async fn repeats_make_room_for_newcomers() {
    let bench = Bench::populated_with(&OPEN);
    let fill = bench.app.store(|store| {
        let mut first = draft("The true one");
        first.sender = named("ada");
        store.add_contribution(&first, 1)?;
        for i in 1..MOST_WAITING {
            let mut repeat = draft(&format!("copy {i}"));
            repeat.sender = named("ADA");
            assert_eq!(store.add_contribution(&repeat, 1)?, Kept::Added);
        }
        Ok(())
    });
    fill.await.unwrap();
    bench.post(PATH, person()).await.expect(201);
    assert_eq!(waiting(&bench).await, MOST_WAITING);
    let kept = bench.app.store(|store| store.contributions(None, 0, 1_000)).await.unwrap();
    let has = |text: &str| kept.iter().any(|c| c.draft.message == text);
    assert!(has("The true one") && has("Hello") && has("copy 2") && !has("copy 1"));
}

#[tokio::test]
async fn only_a_moderator_reads_them() {
    let bench = Bench::populated_with(&OPEN);
    bench.post(PATH, person()).await.expect(201);
    let kept = bench.app.store(|store| store.contributions(None, 0, 1)).await.unwrap();
    let one = format!("{LIST}/{}", kept[0].id);
    let rider = bench.token("ada").await;
    let body = json!({"name": "script", "days": 30, "currentPassword": passphrase("ada")});
    let created = bench.post_as(&rider, "/v1/me/api-tokens", body).await.expect(201);
    let program = created["token"].as_str().unwrap();
    for (token, status) in [(None, 401), (Some(rider.as_str()), 403), (Some(program), 403)] {
        for (method, path, body) in [
            (Method::GET, LIST, None),
            (Method::GET, &*one, None),
            (Method::PATCH, &*one, Some(json!({"state": "accepted"}))),
            (Method::DELETE, &*one, None),
        ] {
            bench.call(method, path, token, body).await.expect(status);
        }
    }
    bench.post_as(program, PATH, person()).await.expect(403);
    assert_eq!(waiting(&bench).await, 1);
    let judge = moderator(&bench).await;
    let answer = bench.get_as(&judge, LIST).await;
    assert_eq!(answer.headers[header::CACHE_CONTROL], "no-store");
    for bad in ["?state=old", "?cursor=x"] {
        bench.get_as(&judge, &format!("{LIST}{bad}")).await.expect(400);
    }
    bench.get_as(&judge, &format!("{LIST}/unknown")).await.expect(404);
}

#[tokio::test]
async fn they_disappear_by_themselves() {
    let bench = Bench::populated_with(&OPEN);
    let now = real_now();
    let store = bench.app.store(move |store| {
        for (text, age, decided) in [
            ("recent", 182, None),
            ("forgotten", 184, None),
            ("settled lately", 500, Some(364)),
            ("settled long ago", 500, Some(366)),
        ] {
            store.add_contribution(&draft(text), now - age * DAY)?;
            if let Some(days) = decided {
                let id = store.contributions(Some(State::New), 0, 9)?.pop().unwrap().id;
                let change = Change { state: Some(State::Answered), note: None };
                store.change_contribution(&id, &change, "m", now - days * DAY)?;
            }
        }
        Ok(())
    });
    store.await.unwrap();
    jobs::maintain(&bench.app).await.unwrap();
    let kept = bench.app.store(|store| store.contributions(None, 0, 9)).await.unwrap();
    let texts: Vec<_> = kept.iter().map(|c| c.draft.message.as_str()).collect();
    assert_eq!(texts, ["recent", "settled lately"]);
}

#[tokio::test]
async fn the_owner_reads_them_on_the_server() {
    let bench = Bench::populated_with(&OPEN);
    bench.post(PATH, person()).await.expect(201);
    let run = |arguments: Vec<String>| {
        bench.app.store(move |store| {
            let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
            let mut out = Vec::new();
            let result = command::run(store, &arguments, &mut out);
            Ok((result.is_ok(), String::from_utf8(out).unwrap()))
        })
    };
    let words = |text: &str| text.split(' ').map(str::to_owned).collect::<Vec<_>>();
    let (_, list) = run(words("list")).await.unwrap();
    assert!(list.ends_with(" | new | person | octo-cat\n"), "{list}");
    assert_eq!(run(words("list accepted")).await.unwrap(), (true, String::new()));
    let (_, export) = run(words("export new")).await.unwrap();
    let full: Value = serde_json::from_str(export.trim()).unwrap();
    assert_eq!((&full["github"], &full["message"]), (&json!("octo-cat"), &json!("Hello")));
    for bad in ["", "list all", "delete", "delete unknown", "invite octo-cat"] {
        assert!(!run(words(bad)).await.unwrap().0, "{bad}");
    }
    let id = full["id"].as_str().unwrap();
    assert!(run(words(&format!("delete {id}"))).await.unwrap().0);
    assert_eq!(waiting(&bench).await, 0);
}
