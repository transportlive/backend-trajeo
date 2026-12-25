//! Development only: televisions that wait with a code, then show a board, against a
//! server in replay mode behind `TRUSTED_PROXIES=1`: each has an address of its own.
//! Used by `scripts/measure.sh`.
//!
//! Usage: televisions waiting <host:port> <count> <seconds>
//!        televisions displaying <host:port> <count> <seconds>
//!        televisions flood <host:port> <count> <seconds>

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use tokio::task::JoinSet;

/// As the app does.
const POLL: Duration = Duration::from_secs(5);
const DISPLAY: Duration = Duration::from_secs(15);
/// Boards and televisions of an account of a merchant.
const BOARDS: usize = 5;
const TELEVISIONS: usize = 10;

#[tokio::main]
async fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [part, host, count, seconds] = &arguments[..] else { bail!("see the file") };
    let (count, seconds) = (count.parse()?, Duration::from_secs(seconds.parse()?));
    match part.as_str() {
        "waiting" => {
            let secrets = open_all(host, count).await?.into_iter().map(|(_, secret)| secret);
            println!("ready");
            ask(format!("http://{host}/v1/televisions"), secrets.collect(), POLL, seconds).await
        }
        "displaying" => {
            let secrets = connect_all(host, count).await?;
            println!("ready");
            ask(format!("http://{host}/v1/display"), secrets, DISPLAY, seconds).await
        }
        "flood" => flood(host, count, seconds).await,
        _ => bail!("see the file"),
    }
}

/// No connection is kept: the server closes an idle one after 15 s.
fn client() -> Result<Client> {
    Ok(Client::builder().no_gzip().pool_idle_timeout(Duration::from_secs(10)).build()?)
}

/// Each in a block of addresses of its own.
fn from(request: RequestBuilder, number: usize) -> RequestBuilder {
    let address = format!("{}.{}.{}.7", 20 + number / 65_536, number / 256 % 256, number % 256);
    request.header("x-forwarded-for", address)
}

async fn read(request: RequestBuilder) -> Result<Value> {
    let answer = request.send().await?.error_for_status()?;
    Ok(serde_json::from_slice(&answer.bytes().await?)?)
}

fn text(value: &Value) -> Result<String> {
    Ok(value.as_str().context("no text")?.to_owned())
}

/// Code and secret of each.
async fn open_all(host: &str, count: usize) -> Result<Vec<(String, String)>> {
    let (client, url) = (client()?, format!("http://{host}/v1/televisions"));
    let mut all = Vec::new();
    for number in 0..count {
        let made = read(from(client.post(&url), number)).await?;
        all.push((text(&made["code"])?, text(&made["secret"])?));
    }
    Ok(all)
}

async fn connect_all(host: &str, count: usize) -> Result<Vec<String>> {
    let client = client()?;
    let config = read(client.get(format!("http://{host}/v1/config"))).await?;
    let list = read(client.get(format!("http://{host}/v1/stops?bbox=4.3,50.8,4.4,50.9"))).await?;
    let stops = list["items"].as_array().context("no stops")?;
    let codes = open_all(host, count).await?;
    let mut secrets = Vec::new();
    // Made up now and forgotten at the end, with the database.
    let run = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    for (shop, group) in codes.chunks(TELEVISIONS).enumerate() {
        let body = json!({ "email": format!("shop{shop}.{run}@example.org"),
            "password": format!("{run} shop {shop}"), "displayName": "Shop",
            "birthDate": "1990-01-01", "termsVersion": config["termsVersion"], "kind": "merchant" });
        let made = client.post(format!("http://{host}/v1/auth/register")).json(&body);
        let token = text(&read(made).await?["accessToken"])?;
        let url = format!("http://{host}/v1/me/boards");
        let mut boards = Vec::new();
        for board in 0..BOARDS {
            let stop = &stops[(shop * BOARDS + board) % stops.len()]["id"];
            let content = json!({ "type": "departures",
                "place": { "type": "stops", "stopIds": [stop] } });
            let body = json!({ "name": "Screen", "content": content });
            boards
                .push(text(&read(client.post(&url).bearer_auth(&token).json(&body)).await?["id"])?);
        }
        for (number, (code, waiting)) in group.iter().enumerate() {
            let connect = format!("{url}/{}/televisions", boards[number % BOARDS]);
            let body = json!({ "code": code, "name": "Television" });
            read(client.post(connect).bearer_auth(&token).json(&body)).await?;
            let fetch = client.get(format!("http://{host}/v1/televisions")).bearer_auth(waiting);
            secrets.push(text(&read(fetch).await?["secret"])?);
        }
    }
    Ok(secrets)
}

/// The same question with each secret, again and again, on a connection of its own.
async fn ask(url: String, secrets: Vec<String>, every: Duration, during: Duration) -> Result<()> {
    let (until, count) = (Instant::now() + during, secrets.len());
    let mut tasks = JoinSet::new();
    for (number, secret) in secrets.into_iter().enumerate() {
        let (client, url) = (client()?, url.clone());
        tasks.spawn(async move {
            let (mut times, mut failures) = (Vec::new(), 0);
            tokio::time::sleep(every.mul_f64(number as f64 / count as f64)).await;
            while Instant::now() < until {
                let started = Instant::now();
                match read(from(client.get(&url), number).bearer_auth(&secret)).await {
                    Ok(_) => times.push(started.elapsed().as_secs_f64() * 1e3),
                    Err(_) => failures += 1,
                }
                tokio::time::sleep(every.saturating_sub(started.elapsed())).await;
            }
            (times, failures)
        });
    }
    let (mut times, mut failures) = (Vec::new(), 0);
    while let Some(done) = tasks.join_next().await {
        let (some, failed) = done?;
        times.extend(some);
        failures += failed;
    }
    times.sort_by(f64::total_cmp);
    let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize];
    println!(
        "{count} televisions: {} answers, {failures} failures, median {:.1} ms, 95 % {:.1} ms, \
         worst {:.1} ms",
        times.len(),
        at(0.5),
        at(0.95),
        at(1.0)
    );
    Ok(())
}

/// An attack: codes asked for from `count` blocks of addresses and never used, while a
/// shop that already waits keeps its place and another one tries to get a code.
async fn flood(host: &str, count: usize, seconds: Duration) -> Result<()> {
    let (client, url) = (client()?, format!("http://{host}/v1/televisions"));
    let shop = text(&read(from(client.post(&url), 13_000_000)).await?["secret"])?;
    let (until, clients) = (Instant::now() + seconds, 64);
    let mut tasks = JoinSet::new();
    for first in 0..clients {
        let (client, url) = (client.clone(), url.clone());
        tasks.spawn(async move {
            let (mut accepted, mut refused, mut number) = (0u32, 0u32, first);
            while Instant::now() < until {
                let answer = from(client.post(&url), number % count).send().await;
                match answer.is_ok_and(|answer| answer.status().is_success()) {
                    true => accepted += 1,
                    false => refused += 1,
                }
                number += clients;
            }
            (accepted, refused)
        });
    }
    let (mut kept, mut lost, mut served, mut full) = (0, 0, 0, 0);
    let mut newcomer = 13_000_001;
    while Instant::now() < until {
        match read(client.get(&url).bearer_auth(&shop)).await {
            Ok(_) => kept += 1,
            Err(_) => lost += 1,
        }
        match read(from(client.post(&url), newcomer)).await {
            Ok(_) => served += 1,
            Err(_) => full += 1,
        }
        newcomer += 1;
        tokio::time::sleep(POLL).await;
    }
    let (mut accepted, mut refused) = (0, 0);
    while let Some(done) = tasks.join_next().await {
        let (some, other) = done?;
        accepted += some;
        refused += other;
    }
    println!(
        "flood: {accepted} codes given, {refused} refused; the shop that waits: {kept} answers, \
         {lost} failures; new shops: {served} served, {full} told to come back"
    );
    Ok(())
}
