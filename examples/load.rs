//! Development only: a load for a server in replay mode, to measure its memory
//! and its processor from outside. Used by `scripts/measure.sh`.
//!
//! Usage: load latency <host:port> <rounds>
//!        load rush <host:port> <clients> <seconds>
//!        load sockets <host:port> <count> <seconds> <percent on the country>
//!        load silent <host:port> <count> <seconds>
//!        load displays <host:port> <count> <seconds> <different stops>

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use reqwest::header::ACCEPT_ENCODING;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Latitude and longitude of the places from which people watch and travel.
const CITIES: [(f64, f64); 12] = [
    (50.8466, 4.3528),
    (51.2194, 4.4025),
    (51.0543, 3.7174),
    (50.6326, 5.5797),
    (50.4674, 4.8720),
    (50.4108, 4.4446),
    (50.4542, 3.9523),
    (50.8798, 4.7005),
    (51.2093, 3.2247),
    (50.6050, 3.3880),
    (49.6833, 5.8167),
    (50.9311, 5.3378),
];
const WORDS: [&str; 8] = [
    "namur",
    "gare",
    "liege%20guil",
    "bruxelles%20midi",
    "antwerpen",
    "station%20gent",
    "mons",
    "71",
];

#[tokio::main]
async fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments[..] {
        ["latency", host, rounds] => latency(host, rounds.parse()?).await,
        ["rush", host, clients, seconds] => rush(host, clients.parse()?, seconds.parse()?).await,
        ["sockets", host, count, seconds, wide] => {
            sockets(host, count.parse()?, seconds.parse()?, wide.parse()?).await
        }
        ["silent", host, count, seconds] => silent(host, count.parse()?, seconds.parse()?).await,
        ["displays", host, count, seconds, stops] => {
            displays(host, count.parse()?, seconds.parse()?, stops.parse()?).await
        }
        _ => bail!("usage: see examples/load.rs"),
    }
}

fn area(city: usize, half: f64) -> [f64; 4] {
    let (lat, lon) = CITIES[city % CITIES.len()];
    [lon - half * 1.5, lat - half, lon + half * 1.5, lat + half]
}

/// One client, one request at a time: what a request costs, not what a queue does.
async fn latency(host: &str, rounds: usize) -> Result<()> {
    let client = reqwest::Client::builder().no_gzip().build()?;
    let get = |path: String| client.get(format!("http://{host}{path}"));
    let bbox = |city, half| area(city, half).map(|v| format!("{v:.4}")).join(",");
    let mut stops = Vec::new();
    for city in 0..CITIES.len() {
        let list = get(format!("/v1/stops?bbox={}", bbox(city, 0.01))).send().await?;
        let list: Value = serde_json::from_slice(&list.bytes().await?)?;
        let items = list["items"].as_array().or(list.as_array()).context("no stops")?;
        stops.extend(items.iter().step_by(9).filter_map(|s| s["id"].as_str().map(str::to_owned)));
    }
    let live: Value =
        serde_json::from_slice(&get("/v1/config".into()).send().await?.bytes().await?)?;
    let now = live["serverTime"].as_i64().context("no time")?;
    let names = [
        "zone",
        "plan",
        "search",
        "departures",
        "stops",
        "vehicles",
        "vehicles, all",
        "routes, gzip",
    ];
    for name in names {
        let (mut times, mut bytes) = (Vec::new(), 0);
        for number in 0..rounds {
            let request = match name {
                "plan" => {
                    let (from, step) = (number % CITIES.len(), 1 + number / 12 % 11);
                    let place = |city: usize| {
                        let (lat, lon) = CITIES[city % CITIES.len()];
                        json!({ "lat": lat, "lon": lon })
                    };
                    let body = json!({ "from": place(from), "to": place(from + step) });
                    client.post(format!("http://{host}/v1/plan")).json(&body)
                }
                "zone" => {
                    let (lat, lon) = CITIES[number % CITIES.len()];
                    let radius = 500 + 250 * (number / CITIES.len());
                    let body = json!({ "center": { "lat": lat, "lon": lon }, "radiusMeters": radius,
                        "from": now - 7 * 86_400, "to": now });
                    client.post(format!("http://{host}/v1/history/zone")).json(&body)
                }
                "search" => get(format!("/v1/search?q={}", WORDS[number % WORDS.len()])),
                "departures" => {
                    get(format!("/v1/stops/{}/departures", stops[number * 7 % stops.len()]))
                }
                "stops" => get(format!("/v1/stops?bbox={}", bbox(number, 0.02))),
                "vehicles" => get(format!("/v1/vehicles?bbox={}", bbox(number, 0.05))),
                "vehicles, all" => get("/v1/vehicles".into()),
                _ => get("/v1/routes".into()).header(ACCEPT_ENCODING, "gzip"),
            };
            let started = Instant::now();
            let answer = request.send().await?.error_for_status()?;
            bytes += answer.bytes().await?.len();
            times.push(started.elapsed().as_secs_f64() * 1e3);
        }
        times.sort_by(f64::total_cmp);
        let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize];
        println!(
            "{name:15} median {:7.2} ms  95 % {:7.2} ms  worst {:7.2} ms  {:8} bytes",
            at(0.5),
            at(0.95),
            at(1.0),
            bytes / rounds
        );
    }
    Ok(())
}

/// Many clients at once: how much the server answers when it has no rest.
async fn rush(host: &str, clients: usize, seconds: u64) -> Result<()> {
    let client = reqwest::Client::builder().no_gzip().build()?;
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut tasks = tokio::task::JoinSet::new();
    for number in 0..clients {
        let bbox = area(number, 0.05).map(|v| format!("{v:.4}")).join(",");
        let url = format!("http://{host}/v1/vehicles?bbox={bbox}");
        let client = client.clone();
        tasks.spawn(async move {
            let mut count = 0u64;
            while Instant::now() < until {
                let answer = client.get(&url).send().await?.error_for_status()?;
                answer.bytes().await?;
                count += 1;
            }
            anyhow::Ok(count)
        });
    }
    let mut count = 0;
    while let Some(done) = tasks.join_next().await {
        count += done??;
    }
    println!("{clients} clients: {:.0} requests a second", count as f64 / seconds as f64);
    Ok(())
}

/// A bare client of the socket: with a library, the test would need more memory
/// than the server. Returns when the server closes, or never.
async fn watch(host: String, request: String, received: Arc<AtomicU64>) -> Result<()> {
    let mut stream = subscribe(&host, &request).await?;
    let mut buffer = [0u8; 2_048];
    let mut spoke = Instant::now();
    loop {
        let read = stream.read(&mut buffer).await?;
        anyhow::ensure!(read > 0, "closed");
        received.fetch_add(read as u64, Relaxed);
        // The server drops who says nothing for 90 seconds.
        if spoke.elapsed() > Duration::from_secs(40) {
            stream.write_all(&[0x8a, 0x80, 0, 0, 0, 0]).await?;
            spoke = Instant::now();
        }
    }
}

async fn subscribe(host: &str, request: &str) -> Result<TcpStream> {
    let mut stream = TcpStream::connect(host).await?;
    let hello = format!(
        "GET /v1/live HTTP/1.1\r\nHost: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    stream.write_all(hello.as_bytes()).await?;
    let mut buffer = [0u8; 2_048];
    let read = stream.read(&mut buffer).await?;
    anyhow::ensure!(buffer[..read].starts_with(b"HTTP/1.1 101"), "refused");
    // A text frame whose mask is zero, hence written as it is.
    let mut frame = vec![0x81];
    match u8::try_from(request.len()).ok().filter(|n| *n < 126) {
        Some(short) => frame.push(0x80 | short),
        None => {
            frame.push(0x80 | 126);
            frame.extend((request.len() as u16).to_be_bytes());
        }
    }
    frame.extend([0; 4]);
    frame.extend(request.as_bytes());
    stream.write_all(&frame).await?;
    Ok(stream)
}

/// An attack: sockets that ask for the whole country and never read, opened again
/// without end, while an honest client asks for the stops.
async fn silent(host: &str, count: usize, seconds: u64) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(seconds);
    let request = json!({ "type": "subscribe", "bbox": [1.0, 47.0, 9.0, 54.0] }).to_string();
    let opened = Arc::<AtomicU64>::default();
    for _ in 0..count {
        let (host, request, opened) = (host.to_owned(), request.clone(), opened.clone());
        tokio::spawn(async move {
            loop {
                let socket = subscribe(&host, &request).await;
                opened.fetch_add(u64::from(socket.is_ok()), Relaxed);
                tokio::time::sleep(Duration::from_secs(if socket.is_ok() { 20 } else { 1 })).await;
            }
        });
    }
    let client = reqwest::Client::builder().timeout(Duration::from_secs(5)).build()?;
    let (mut good, mut bad, mut worst) = (0, 0, Duration::ZERO);
    while Instant::now() < until {
        let started = Instant::now();
        let answer = client.get(format!("http://{host}/v1/stops?bbox=4.3,50.8,4.4,50.9")).send();
        match answer.await.and_then(reqwest::Response::error_for_status) {
            Ok(_) => good += 1,
            Err(_) => bad += 1,
        }
        worst = worst.max(started.elapsed());
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    println!(
        "{} sockets opened; the other client: {good} answers, {bad} failures, {:.2} s at most",
        opened.load(Relaxed),
        worst.as_secs_f64()
    );
    Ok(())
}

async fn sockets(host: &str, count: usize, seconds: u64, wide: usize) -> Result<()> {
    let (near, far) = (Arc::<AtomicU64>::default(), Arc::<AtomicU64>::default());
    let closed = Arc::<AtomicU64>::default();
    let mut is_far = 0;
    for number in 0..count {
        let whole = number % 100 < wide;
        is_far += usize::from(whole);
        // Nobody looks at exactly the same area as another.
        let bbox = match whole {
            true => [1.0, 47.0, 9.0, 54.0],
            false => area(number, 0.03 + (number % 97) as f64 * 0.001),
        };
        let request = json!({ "type": "subscribe", "bbox": bbox }).to_string();
        let received = if whole { far.clone() } else { near.clone() };
        let (host, closed) = (host.to_owned(), closed.clone());
        tokio::spawn(async move {
            if watch(host, request, received).await.is_err() {
                closed.fetch_add(1, Relaxed);
            }
        });
        if number % 20 == 19 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    // The first answer is not part of the regular traffic.
    tokio::time::sleep(Duration::from_secs(10)).await;
    let before = [&near, &far].map(|n| n.load(Relaxed));
    println!("ready");
    tokio::time::sleep(Duration::from_secs(seconds)).await;
    for (name, sum, before, clients) in
        [("city", &near, before[0], count - is_far), ("country", &far, before[1], is_far)]
    {
        if clients > 0 {
            let each = (sum.load(Relaxed) - before) as f64 / clients as f64;
            let hour = each * 3_600.0 / seconds as f64 / 1e6;
            println!("{name:8} {clients:5} clients, {hour:.2} MB an hour each");
        }
    }
    println!("closed   {}", closed.load(Relaxed));
    Ok(())
}

/// Boards of an account of a merchant.
const BOARDS: usize = 5;
/// As the app does.
const EVERY: Duration = Duration::from_secs(15);

/// Screens of shops, each with its own link, that ask every 15 seconds.
async fn displays(host: &str, count: usize, seconds: u64, stops: usize) -> Result<()> {
    let client = reqwest::Client::builder().no_gzip().build()?;
    let read = async |request: reqwest::RequestBuilder| -> Result<Value> {
        let answer = request.send().await?.error_for_status()?;
        Ok(serde_json::from_slice(&answer.bytes().await?)?)
    };
    let config = read(client.get(format!("http://{host}/v1/config"))).await?;
    let mut ids: Vec<String> = Vec::new();
    for city in 0..CITIES.len() {
        let bbox = area(city, 0.04).map(|v| format!("{v:.4}")).join(",");
        let list = read(client.get(format!("http://{host}/v1/stops?bbox={bbox}"))).await?;
        let items = list["items"].as_array().context("no stops")?;
        ids.extend(items.iter().filter_map(|s| s["id"].as_str().map(str::to_owned)));
    }
    anyhow::ensure!(ids.len() >= stops, "{} stops only", ids.len());
    let mut secrets = Vec::new();
    // Made up now and forgotten at the end, with the database.
    let run = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    for number in 0..count.div_ceil(BOARDS) {
        let body = json!({ "email": format!("shop{number}.{run}@example.org"),
            "password": format!("{run} shop {number}"), "displayName": "Shop",
            "birthDate": "1990-01-01", "termsVersion": config["termsVersion"], "kind": "merchant" });
        let made = client.post(format!("http://{host}/v1/auth/register")).json(&body);
        let session = read(made).await?;
        let token = session["accessToken"].as_str().context("no session")?;
        for board in 0..BOARDS {
            let stop = &ids[(number * BOARDS + board) % stops * ids.len() / stops];
            let content = json!({ "type": "departures",
                "place": { "type": "stops", "stopIds": [stop] } });
            let url = format!("http://{host}/v1/me/boards");
            let body = json!({ "name": "Screen", "content": content });
            let made = read(client.post(&url).bearer_auth(token).json(&body)).await?;
            let id = made["id"].as_str().context("no board")?;
            let link = read(client.post(format!("{url}/{id}/link")).bearer_auth(token)).await?;
            secrets.push(link["secret"].as_str().context("no link")?.to_owned());
        }
    }
    println!("ready");
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut tasks = tokio::task::JoinSet::new();
    for (number, secret) in secrets.into_iter().take(count).enumerate() {
        // Each screen has its own connection.
        // The server closes an idle connection after 15 s, just when the next question leaves.
        let client = reqwest::Client::builder()
            .no_gzip()
            .pool_idle_timeout(Duration::from_secs(10))
            .build()?;
        let url = format!("http://{host}/v1/display");
        tasks.spawn(async move {
            let (mut times, mut bytes, mut failures) = (Vec::new(), 0, 0);
            tokio::time::sleep(EVERY.mul_f64(number as f64 / count as f64)).await;
            while Instant::now() < until {
                let started = Instant::now();
                match client.get(&url).bearer_auth(&secret).send().await {
                    Ok(answer) if answer.status().is_success() => {
                        bytes += answer.bytes().await.map_or(0, |body| body.len());
                        times.push(started.elapsed().as_secs_f64() * 1e3);
                    }
                    // Some of them, to know why.
                    other => {
                        failures += 1;
                        if number % 100 == 0 {
                            eprintln!("{:?}", other.map(|answer| answer.status()));
                        }
                    }
                }
                tokio::time::sleep(EVERY.saturating_sub(started.elapsed())).await;
            }
            (times, bytes, failures)
        });
    }
    let (mut times, mut bytes, mut failures) = (Vec::new(), 0, 0);
    while let Some(done) = tasks.join_next().await {
        let (some, read, failed) = done?;
        times.extend(some);
        bytes += read;
        failures += failed;
    }
    times.sort_by(f64::total_cmp);
    let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize];
    println!(
        "{count} screens, {stops} stops: {} answers, {failures} failures, median {:.1} ms, \
         95 % {:.1} ms, worst {:.1} ms, {} bytes",
        times.len(),
        at(0.5),
        at(0.95),
        at(1.0),
        bytes / times.len()
    );
    Ok(())
}
