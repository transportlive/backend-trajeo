//! The pages for search engines: which exist, which may be indexed, and that
//! nothing written in a feed gets out of its place.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU32, Ordering};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, header};
use bus_backend::carriers::Registry;
use bus_backend::carriers::merge::merge;
use bus_backend::carriers::tec::{Tec, model::IMPORT};
use bus_backend::core::clock::Clock;
use bus_backend::core::random::random_token;
use bus_backend::timetable::Timetable;
use bus_backend::timetable::build::{Import, build};
use common::{Answer, Bench, now};
use serde_json::Value;

const SITE: &str = "https://trajeo.example";
/// Closes a tag, an attribute, a script, a comment; then XML, a bidirectional
/// mark and Markdown.
const HOSTILE: &str = "</script><script>alert(1)</script>\"' onload=x --> ]]> &amp; \u{202e}[a](b)";

/// A railway with a stop in each corner, and a bus that nobody needs.
fn network(station: &str, line: &str) -> Timetable {
    let quoted = |text: &str| format!("\"{}\"", text.replace('"', "\"\""));
    let mut trips = String::from("trip_id,route_id,service_id,trip_headsign,direction_id\n");
    let mut times = String::from("trip_id,stop_id,stop_sequence,arrival_time,departure_time\n");
    for hour in 6..20 {
        trips += &format!("T{hour},S1,all,{},0\n", quoted(station));
        times += &format!(
            "T{hour},A,1,{hour}:00:00,{hour}:00:00\nT{hour},B,2,{hour}:30:00,{hour}:30:00\n"
        );
    }
    trips += "X,9,all,School,0\n";
    times += "X,A,1,08:00:00,08:00:00\nX,C,2,08:10:00,08:10:00\n";
    let mut files = HashMap::from([
        (
            "routes.txt",
            format!(
                "route_id,route_short_name,route_long_name,route_type\nS1-1,S1,{},2\n9,9,Rare,3\n",
                quoted(line)
            )
            .replace("S1-1,", "S1,"),
        ),
        (
            "stops.txt",
            format!(
                "stop_id,stop_name,stop_lat,stop_lon\nA,{},50.4669,4.8674\nB,Quiet Place,50.6,4.9\n\
                 C,Lonely,50.7,4.9\n",
                quoted(station)
            ),
        ),
        (
            "calendar_dates.txt",
            "service_id,date,exception_type\nall,20261223,1\nall,20261226,1\n".to_owned(),
        ),
        ("trips.txt", trips),
        ("stop_times.txt", times),
    ]);
    let import = Import { clean_name: str::to_owned, ..IMPORT };
    merge(vec![build(&mut files, &import, None).unwrap().0], bus_backend::testing::DAY).unwrap()
}

/// A public site, except for the settings given.
fn bench(settings: &[(&str, &str)], timetable: Timetable) -> Bench {
    let secret = random_token();
    let public = [
        ("APP_ENV", "production"),
        ("FEED_MODE", "live"),
        ("BMC_PARTNER_KEY", "none"),
        ("TRUSTED_PROXIES", "0"),
        ("JWT_SECRET", secret.as_str()),
        ("SITE_URL", SITE),
        ("API_URL", "https://trajeo.example/api"),
        ("RATE_FACTOR", "1"),
    ];
    let all = [settings, &public[..]].concat();
    Bench::of(&all, Clock::Fixed(now()), timetable, Registry::of(vec![&Tec]))
}

/// Each request from another client: the limits have their own test.
async fn read(bench: &Bench, path: &str) -> Answer {
    static CLIENTS: AtomicU32 = AtomicU32::new(0x0b00_0001);
    let client = Ipv4Addr::from(CLIENTS.fetch_add(256, Ordering::Relaxed));
    let request = Request::get(path).extension(ConnectInfo(SocketAddr::from((client, 1))));
    bench.send(request.body(Body::empty()).unwrap()).await
}

fn site() -> Bench {
    bench(&[], network("Gare d'Été", "Été – Quiet"))
}

fn text(answer: &Answer) -> String {
    String::from_utf8(answer.body.clone()).unwrap()
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Vec<&'a str> {
    text.split(start).skip(1).map(|rest| rest.split(end).next().unwrap()).collect()
}

async fn addresses(site: &Bench) -> Vec<String> {
    let index = text(&read(site, "/pages/sitemap.xml").await);
    let mut all = Vec::new();
    for part in between(&index, "<loc>", "</loc>") {
        let part = part.strip_prefix(SITE).unwrap();
        let list = text(&read(site, &format!("/pages{part}")).await);
        all.extend(between(&list, "<url><loc>", "</loc>").into_iter().map(str::to_owned));
    }
    all
}

fn unescaped(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

#[tokio::test]
async fn every_address_of_the_sitemap_is_a_page_of_its_own() {
    let bench = site();
    let all = addresses(&bench).await;
    assert!(all.iter().any(|a| a.contains("/fr/arret/gare-d-ete-")), "{all:?}");
    assert!(!all.iter().any(|a| a.contains("lonely") || a.contains("-9-rare")), "thin pages");
    let (mut titles, mut descriptions) = (HashSet::new(), HashSet::new());
    for address in &all {
        let answer = read(&bench, &format!("/pages{}", address.strip_prefix(SITE).unwrap())).await;
        assert_eq!(answer.status, 200, "{address}");
        assert!(answer.headers.get("x-robots-tag").is_none());
        let page = text(&answer);
        assert_eq!(page.matches("<h1").count(), 1, "{address}");
        assert_eq!(between(&page, "rel=\"canonical\" href=\"", "\""), [address]);
        let title = between(&page, "<title>", "</title>")[0].to_owned();
        assert!(titles.insert(title.clone()), "{title}");
        assert!(!title.to_lowercase().contains("offici"), "{title}");
        assert!(!page.contains("{{"), "{address}");
        let description = between(&page, "name=\"description\" content=\"", "\"")[0].to_owned();
        assert!(descriptions.insert(description), "{address}");
        // What machines are told is what people read.
        let shown = page.split("<body>").nth(1).unwrap();
        for data in between(&page, "<script type=\"application/ld+json\">", "</script>") {
            let data: Value = serde_json::from_str(data).unwrap();
            assert_eq!(data["@context"], "https://schema.org");
            for item in data["itemListElement"].as_array().into_iter().flatten() {
                let name = item["name"].as_str().unwrap();
                assert!(unescaped(shown).contains(name), "{name} is not on {address}");
            }
        }
        // Every link of ours leads somewhere.
        for link in between(shown, "href=\"/", "\"") {
            let is_page = ["fr/", "nl/", "en/"].iter().any(|l| link.starts_with(l));
            if is_page {
                assert_eq!(read(&bench, &format!("/pages/{link}")).await.status, 200, "{link}");
            }
        }
    }
}

#[tokio::test]
async fn translations_name_each_other() {
    let bench = site();
    let alternates = async |path: &str| {
        let page = text(&read(&bench, &format!("/pages{path}")).await);
        let mut all: Vec<String> = between(&page, "<link rel=\"alternate\" ", ">")
            .into_iter()
            .map(str::to_owned)
            .collect();
        all.sort();
        all
    };
    for paths in [
        ["/fr/", "/nl/", "/en/"],
        ["/fr/temps-reel", "/nl/realtime", "/en/real-time"],
        ["/fr/ville/namur", "/nl/stad/namen", "/en/city/namur"],
        ["/fr/transporteur/tec", "/nl/vervoerder/tec", "/en/carrier/tec"],
    ] {
        let first = alternates(paths[0]).await;
        assert_eq!(first.len(), 4, "three languages and the default: {first:?}");
        assert!(paths.iter().all(|p| first.iter().any(|a| a.contains(&format!("{SITE}{p}\"")))));
        assert_eq!(alternates(paths[1]).await, first);
        assert_eq!(alternates(paths[2]).await, first);
    }
}

#[tokio::test]
async fn names_of_a_feed_stay_text() {
    let bench = bench(&[], network(HOSTILE, HOSTILE));
    let all = addresses(&bench).await;
    for address in all.iter().map(|a| a.strip_prefix(SITE).unwrap()) {
        let page = text(&read(&bench, &format!("/pages{address}")).await);
        assert!(!page.contains("alert(1)</script>") && !page.contains("<script>"), "{address}");
        assert!(!page.contains("\" onload") && !page.contains('\u{202e}'), "{address}");
        assert_eq!(page.matches("<script").count(), page.matches("</script>").count());
        for data in between(&page, "<script type=\"application/ld+json\">", "</script>") {
            serde_json::from_str::<Value>(data).unwrap();
        }
    }
    let station = all.iter().find(|a| a.contains("/arret/script")).unwrap();
    let page = text(&read(&bench, &format!("/pages{}", station.strip_prefix(SITE).unwrap())).await);
    assert!(page.contains("&lt;/script&gt;"), "the name is shown as it is written");
    assert!(page.contains("\\u003c/script\\u003e"), "and given to machines");
}

/// What the web server puts in the page of a shared stop.
#[tokio::test]
async fn a_shared_stop_says_its_name_and_nothing_else_gets_in() {
    let bench = site();
    let answer = read(&bench, "/pages/preview/stop/tec%3AA").await;
    assert_eq!(answer.status, 200);
    assert_eq!(answer.headers["x-robots-tag"], "noindex");
    assert!(answer.headers[header::CACHE_CONTROL].to_str().unwrap().contains("max-age=3600"));
    let head = text(&answer);
    assert!(head.starts_with("<title>Gare d&#39;Été"), "{head}");
    let title = between(&head, "property=\"og:title\" content=\"", "\"")[0];
    assert_eq!(unescaped(title), "Gare d'Été\u{a0}: prochains départs");
    assert!(head.contains(&format!("content=\"{SITE}/share.jpg\"")));
    assert!(!head.contains("canonical") && !head.contains("noindex"), "{head}");
    assert_eq!(text(&read(&bench, "/pages/preview/stop/tec:A").await), head, "same stop");
    // Neither a server without a public address nor an unknown stop invents one.
    let local = Bench::of(&[], Clock::Fixed(now()), network("A", "B"), Registry::of(vec![&Tec]));
    assert!(!text(&read(&local, "/pages/preview/stop/tec:A").await).contains("og:image"));
    for unknown in ["tec:none", "%22%3E%3Cscript%3E", "A%0D%0AX-Bad:%201", "%C3%A9%F0%9F%9A%8C"] {
        let answer = read(&bench, &format!("/pages/preview/stop/{unknown}")).await;
        assert_eq!((answer.status.as_u16(), answer.body.len()), (404, 0), "{unknown}");
    }

    let hostile = bench_of_hostile_names();
    let head = text(&read(&hostile, "/pages/preview/stop/tec:A").await);
    let tags = head.matches('<').count();
    assert_eq!(tags, text(&read(&bench, "/pages/preview/stop/tec:A").await).matches('<').count());
    assert_eq!(head.matches("<title>").count(), 1);
    assert!(!head.contains("<script") && !head.contains("\" onload") && !head.contains('\u{202e}'));
    // The web server reads commands in comments.
    assert!(!head.contains("<!--"));
}

/// The web server asks for all its visitors: names of stops made up by one of them must
/// not take the place of the pages.
#[tokio::test]
async fn shared_stops_and_pages_have_allowances_of_their_own() {
    let bench = site();
    let web = SocketAddr::from(([172, 30, 0, 4], 1));
    let ask = async |path: String| {
        let request = Request::get(path).extension(ConnectInfo(web));
        bench.send(request.body(Body::empty()).unwrap()).await.status.as_u16()
    };
    let mut last = 0;
    for number in 0..700 {
        last = ask(format!("/pages/preview/stop/tec:none-{number}")).await;
    }
    assert_eq!(last, 429, "names of stops are limited");
    assert_eq!(ask("/pages/fr/nothing".to_owned()).await, 404, "pages are still answered");
}

fn bench_of_hostile_names() -> Bench {
    let name = format!("{HOSTILE}<!--#include virtual=\"/etc/passwd\" -->");
    bench(&[], network(&name, HOSTILE))
}

#[tokio::test]
async fn an_address_that_changed_leads_to_the_new_one() {
    let bench = site();
    let all = addresses(&bench).await;
    let find = |part: &str| {
        let found = all.iter().find(|a| a.contains(part)).unwrap();
        found.strip_prefix(SITE).unwrap().to_owned()
    };
    let (stop, line) = (find("/fr/arret/gare"), find("/fr/ligne/"));
    let key = stop.rsplit_once('-').unwrap().1;
    let moved = async |from: &str, to: &str| {
        let answer = read(&bench, &format!("/pages{from}")).await;
        assert_eq!(answer.status, 301, "{from}");
        assert_eq!(answer.headers[header::LOCATION], to, "{from}");
    };
    moved(&format!("/fr/arret/old-name-{key}"), &stop).await;
    moved(&format!("/nl/halte/gare-d-ete-{key}"), &stop).await;
    moved(&format!("{stop}/"), &stop).await;
    moved("/fr", "/fr/").await;
    let (readable, _) = line.rsplit_once('-').unwrap();
    moved(&format!("{readable}-00000000"), &line).await;
    for path in [
        "/fr/arret/gare-00000000",
        "/fr/arret/gare",
        "/fr/ville/atlantis",
        "/fr/transporteur/x",
        "/fr/transporteur/tec/arrets-z",
        "/fr/x/y/z",
        "/xx/",
        "/fr/%3Cscript%3E",
        "/fr/../v1/me",
        "/fr/stop/gare",
        "/sitemaps/x.xml",
        "/sitemaps/general",
    ] {
        let answer = read(&bench, &format!("/pages{path}")).await;
        assert_eq!(answer.status, 404, "{path}");
        assert!(!text(&answer).contains("canonical"), "{path}");
    }
    assert_eq!(read(&bench, "/pages/fr/%3Cscript%3E").await.headers["x-robots-tag"], "noindex");
}

#[tokio::test]
async fn nothing_is_indexed_without_a_public_address_and_real_data() {
    let cases: [&[(&str, &str)]; 4] = [
        &[("SITE_URL", "")],
        &[("APP_ENV", "development")],
        &[("FEED_MODE", "replay")],
        &[("ROBOTS_SEARCH", "refuse")],
    ];
    for settings in cases {
        let bench = bench(settings, network("Gare", "Line"));
        for path in ["/fr/", "/nl/stad/namen", "/en/carrier/tec"] {
            let answer = read(&bench, &format!("/pages{path}")).await;
            assert_eq!(answer.status, 200, "people may still read it");
            assert_eq!(answer.headers["x-robots-tag"], "noindex", "{settings:?}");
            assert!(text(&answer).contains("<meta name=\"robots\" content=\"noindex\">"));
        }
        let robots = text(&read(&bench, "/pages/robots.txt").await);
        assert!(robots.ends_with("User-agent: *\nDisallow: /\n"), "{robots}");
        assert_eq!(read(&bench, "/pages/sitemap.xml").await.status, 404);
        assert_eq!(read(&bench, "/pages/llms.txt").await.status, 404);
    }
}

#[tokio::test]
async fn robots_are_told_what_the_owner_chose() {
    let group = |robots: &str, name: &str| {
        let groups: Vec<&str> = robots.split("\n\n").collect();
        let found = groups.iter().find(|g| g.lines().any(|l| l == format!("User-agent: {name}")));
        found.unwrap().contains("Disallow: /")
    };
    let robots = async |settings: &[(&str, &str)]| {
        let bench = bench(settings, network("Gare", "Line"));
        text(&read(&bench, "/pages/robots.txt").await)
    };
    let usual = robots(&[]).await;
    assert!(group(&usual, "GPTBot") && group(&usual, "CCBot"), "no training by default");
    assert!(!group(&usual, "OAI-SearchBot") && !group(&usual, "*"));
    assert!(usual.contains(&format!("Sitemap: {SITE}/sitemap.xml")));
    let other = robots(&[("ROBOTS_TRAINING", "allow"), ("ROBOTS_ANSWERS", "refuse")]).await;
    assert!(!group(&other, "GPTBot") && group(&other, "PerplexityBot"));
    let api = read(&site(), "/robots.txt").await;
    assert_eq!(text(&api), "User-agent: *\nDisallow: /pages/\n");
}

/// The web server asks for all its visitors from one address: what they ask for,
/// real or not, is counted apart and more widely than the requests of a client.
#[tokio::test]
async fn the_web_server_has_an_allowance_of_its_own() {
    let bench = site();
    let web = SocketAddr::from(([172, 30, 0, 4], 1));
    let mut seen = Vec::new();
    for number in 0..601 {
        let path = format!("/pages/fr/nothing-{number}");
        let request = Request::get(path).extension(ConnectInfo(web));
        seen.push(bench.send(request.body(Body::empty()).unwrap()).await.status.as_u16());
    }
    assert!(seen[..600].iter().all(|status| *status == 404), "{seen:?}");
    let config = Request::get("/v1/config").extension(ConnectInfo(web));
    let config = bench.send(config.body(Body::empty()).unwrap()).await;
    assert_eq!(config.status.as_u16(), 200, "the other allowance is whole");
    let missing = read(&bench, "/pages/fr/nothing").await;
    let kept = missing.headers[header::CACHE_CONTROL].to_str().unwrap();
    assert_eq!(kept, "public, max-age=600");
}

#[tokio::test]
async fn pages_are_safe_to_keep_and_run_nothing() {
    let bench = site();
    let answer = read(&bench, "/pages/fr/").await;
    let policy = answer.headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(!policy.contains("script-src") && !policy.contains("unsafe"), "{policy}");
    assert!(policy.starts_with("default-src 'none'"));
    assert_eq!(answer.headers[header::CONTENT_LANGUAGE], "fr");
    assert!(answer.headers[header::CACHE_CONTROL].to_str().unwrap().contains("max-age=3600"));
    let page = text(&answer);
    assert!(!page.contains(" style=\"") && !page.contains(" onclick"));
    let tag = answer.headers[header::ETAG].clone();
    let again = Request::get("/pages/fr/").header(header::IF_NONE_MATCH, tag);
    let again = bench.send(again.body(Body::empty()).unwrap()).await;
    assert_eq!((again.status.as_u16(), again.body.len()), (304, 0));
    // The rest of the service keeps its own policy.
    let other = read(&bench, "/v1/config").await;
    let policy = other.headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert_eq!(policy, "default-src 'none'; frame-ancestors 'none'");
    let guide = text(&read(&bench, "/pages/llms.txt").await);
    assert!(guide.starts_with("# Trajeo\n\n> ") && guide.contains(&format!("]({SITE}/en/api)")));
}

#[tokio::test]
async fn nothing_says_where_a_vehicle_is() {
    let bench = site().populate();
    for address in addresses(&bench).await {
        let page =
            text(&read(&bench, &format!("/pages{}", address.strip_prefix(SITE).unwrap())).await);
        for word in ["tripId", "\"handle\"", "/vehicle/", "speedKmh"] {
            assert!(!page.contains(word), "{word} on {address}");
        }
    }
}
