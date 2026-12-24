//! Polls the operator's feeds. One poller per deployment: the quota is shared.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use bytes::{Bytes, BytesMut};
use reqwest::header::{ETAG, IF_NONE_MATCH, RETRY_AFTER};
use reqwest::{Client, Response, StatusCode};
use tokio::io::AsyncWriteExt;
use tokio::time::Instant;
use tracing::{info, warn};

use super::parse;
use crate::app::App;
use crate::clock::real_now;
use crate::gtfs::{Timetable, snapshot};
use crate::live::engine::Engine;

/// Decompressed size limit of a realtime feed; the largest one is about 7 MB.
const MAX_FEED_BYTES: usize = 32 * 1024 * 1024;
/// Longest conversion of an archive.
const BUILD_TIMEOUT: Duration = Duration::from_secs(300);
/// An archive that could not be used is not downloaded again before this.
const REJECTED_SECONDS: i64 = 86_400;
const MAX_STATIC_BYTES: u64 = 400 * 1024 * 1024;
/// Longest wait that the operator may ask for.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(600);
/// Longest wait after errors, in seconds. Short: the map is empty meanwhile, and
/// this is still far fewer calls than when all goes well.
const MAX_BACKOFF: u32 = 120;
/// A whole feed must arrive within this many seconds, however slowly it drips:
/// the feeds are read one after the other.
const FETCH_TIMEOUT: u32 = 30;
/// Seconds between two publications when the positions feed brings nothing.
const PUBLISH_PERIOD: u32 = 18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Vehicles,
    TripUpdates,
    Alerts,
}

struct Source {
    kind: Kind,
    url: String,
    period: Duration,
    etag: Option<String>,
    failures: u32,
    due: Instant,
}

pub enum Fetched {
    Unchanged,
    /// The server asked to wait.
    Limited(Duration),
    Body {
        bytes: Bytes,
        etag: Option<String>,
    },
}

pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("bus-backend/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

struct Upstream {
    client: Client,
    key: String,
}

impl Upstream {
    async fn get(&self, url: &str, etag: Option<&str>) -> Result<Response> {
        let mut request = self.client.get(url).header("bmc-partner-key", &self.key);
        if let Some(etag) = etag {
            request = request.header(IF_NONE_MATCH, etag);
        }
        // The URL is dropped from errors; it is not secret but adds nothing.
        Ok(request.send().await.map_err(reqwest::Error::without_url)?)
    }

    async fn fetch(&self, url: &str, etag: Option<&str>) -> Result<Fetched> {
        let mut response = self.get(url, etag).await?;
        match response.status() {
            StatusCode::NOT_MODIFIED => return Ok(Fetched::Unchanged),
            StatusCode::TOO_MANY_REQUESTS => return Ok(Fetched::Limited(retry_after(&response))),
            StatusCode::OK => {}
            status => bail!("upstream answered {status}"),
        }
        let etag = header(&response, ETAG);
        let mut bytes = BytesMut::new();
        while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
            ensure!(bytes.len() + chunk.len() <= MAX_FEED_BYTES, "feed too large");
            bytes.extend_from_slice(&chunk);
        }
        Ok(Fetched::Body { bytes: bytes.freeze(), etag })
    }
}

fn header(response: &Response, name: reqwest::header::HeaderName) -> Option<String> {
    Some(response.headers().get(name)?.to_str().ok()?.to_owned())
}

fn retry_after(response: &Response) -> Duration {
    let seconds = header(response, RETRY_AFTER).and_then(|v| v.parse().ok()).unwrap_or(60);
    Duration::from_secs(seconds).min(MAX_RETRY_AFTER)
}

/// Doubles with each failure, plus up to 20 % so that retries spread out.
fn backoff(period: Duration, failures: u32, max: Duration) -> Duration {
    let wait = period.saturating_mul(1 << failures.min(6)).min(max).max(period);
    wait + wait.mul_f64(f64::from(crate::random::random_u32()) / f64::from(u32::MAX) * 0.2)
}

/// An error page can come with status 200 and parse as a feed without entities.
fn check_time(feed_time: i64) -> Result<()> {
    ensure!(feed_time > 0, "no feed header");
    Ok(())
}

/// Applies one downloaded feed. Blocking.
fn apply(engine: &mut Engine, app: &App, kind: Kind, bytes: &[u8]) -> Result<()> {
    match kind {
        Kind::Vehicles => {
            let feed = parse::vehicles(bytes)?;
            check_time(feed.feed_time)?;
            // A cache may serve an old copy: what we have is better.
            let current = engine.vehicles_time();
            ensure!(
                feed.feed_time >= current || current > app.clock.now(),
                "older than the current positions"
            );
            engine.set_vehicles(feed.feed_time, feed.items);
        }
        Kind::TripUpdates => {
            let feed = parse::trip_updates(bytes)?;
            check_time(feed.feed_time)?;
            let now = app.clock.now();
            app.stats.observe(now, app.punctuality.observe(&engine.timetable, &feed.items, now));
            engine.set_updates(feed.items);
        }
        Kind::Alerts => {
            let feed = parse::alerts(bytes)?;
            check_time(feed.feed_time)?;
            engine.set_alerts(feed.feed_time, feed.items);
        }
    }
    Ok(())
}

pub async fn run(app: Arc<App>, engine: Engine) -> Result<()> {
    run_at(app, engine, Duration::from_secs(1)).await
}

/// `second` is the unit of every period, so that tests can run faster.
pub async fn run_at(app: Arc<App>, engine: Engine, second: Duration) -> Result<()> {
    let base = app.config.upstream_url.trim_end_matches('/').to_owned();
    let upstream = Arc::new(Upstream { client: client()?, key: app.config.partner_key.0.clone() });
    let engine = Arc::new(Mutex::new(engine));
    tokio::spawn(watch_static(app.clone(), upstream.clone(), engine.clone(), base.clone()));

    let now = Instant::now();
    let source = |kind, path: &str, seconds| Source {
        kind,
        url: format!("{base}/gtfs/feed/tec/rt/{path}"),
        period: second * seconds,
        etag: None,
        failures: 0,
        due: now,
    };
    // Delays first, so that the first positions already have them.
    let mut sources = [
        source(Kind::TripUpdates, "trip-update", 30),
        source(Kind::Alerts, "alert", 120),
        source(Kind::Vehicles, "vehicle-position", 15),
    ];
    // Buses must turn stale and disappear even when the feed stops, so the state
    // is also published when no positions tick has come for a while.
    let publish_period = second * PUBLISH_PERIOD;
    let mut publish_due = now + publish_period;
    loop {
        let Some(source) = sources.iter_mut().min_by_key(|s| s.due) else { return Ok(()) };
        if publish_due < source.due {
            tokio::time::sleep_until(publish_due).await;
            publish(&app, &engine).await?;
            publish_due = Instant::now() + publish_period;
            continue;
        }
        tokio::time::sleep_until(source.due).await;
        let started = Instant::now();
        let fetch = upstream.fetch(&source.url, source.etag.as_deref());
        let result = match tokio::time::timeout(second * FETCH_TIMEOUT, fetch).await {
            Ok(result) => result,
            Err(_) => Err(anyhow::anyhow!("too slow")),
        };
        let mut body = None;
        let wait = match result {
            Ok(Fetched::Unchanged) => {
                source.failures = 0;
                source.period
            }
            Ok(Fetched::Limited(wait)) => {
                source.failures += 1;
                warn!(feed = ?source.kind, seconds = wait.as_secs(), "upstream quota reached");
                wait.max(source.period)
            }
            Ok(Fetched::Body { bytes, etag }) => {
                source.failures = 0;
                body = Some((bytes, etag));
                source.period
            }
            Err(error) => {
                source.failures += 1;
                warn!(feed = ?source.kind, failures = source.failures, %error, "feed not read");
                backoff(source.period, source.failures, second * MAX_BACKOFF)
            }
        };
        source.due = started + wait;

        let kind = source.kind;
        if let Some((bytes, etag)) = body {
            let (app, engine) = (app.clone(), engine.clone());
            let applied = tokio::task::spawn_blocking(move || {
                let mut engine = engine.lock().unwrap_or_else(|e| e.into_inner());
                apply(&mut engine, &app, kind, &bytes)
            });
            match applied.await? {
                Ok(()) => source.etag = etag,
                // A feed that could not be parsed must be downloaded again.
                Err(error) => warn!(feed = ?kind, %error, "feed not understood"),
            }
        }
        if kind == Kind::Vehicles {
            publish(&app, &engine).await?;
            publish_due = Instant::now() + publish_period;
        }
    }
}

async fn publish(app: &Arc<App>, engine: &Arc<Mutex<Engine>>) -> Result<()> {
    let (app, engine) = (app.clone(), engine.clone());
    tokio::task::spawn_blocking(move || {
        let mut engine = engine.lock().unwrap_or_else(|e| e.into_inner());
        app.publish(engine.refresh(app.clock.now()));
    })
    .await?;
    Ok(())
}

/// Runs `build-timetable` in a child process: its memory goes away with it.
pub async fn build_in_child(zip: &Path, output: &Path) -> Result<()> {
    let status = tokio::process::Command::new(std::env::current_exe()?)
        .arg("build-timetable")
        .arg(zip)
        .arg(output)
        .kill_on_drop(true)
        .status();
    // Usually a few seconds. The child is killed when the wait ends.
    let status = tokio::time::timeout(BUILD_TIMEOUT, status)
        .await
        .context("build-timetable took too long")??;
    ensure!(status.success(), "build-timetable failed: {status}");
    Ok(())
}

/// Refuses a new timetable that lost a large part of the network.
fn check_replacement(old: &Timetable, new: &Timetable, today: crate::time::Day) -> Result<()> {
    ensure!(new.routes.len() * 2 >= old.routes.len(), "half of the routes are gone");
    ensure!(new.stops.len() * 2 >= old.stops.len(), "half of the stops are gone");
    ensure!(new.trips.len() * 4 >= old.trips.len(), "most trips are gone");
    ensure!(new.last_day >= today, "the new timetable is already over");
    Ok(())
}

/// Folder of the last downloaded archive, inside the data folder.
pub const UPDATE_DIR: &str = "update";

async fn watch_static(
    app: Arc<App>,
    upstream: Arc<Upstream>,
    engine: Arc<Mutex<Engine>>,
    base: String,
) {
    let url = static_url(&base);
    loop {
        match update_static(&app, &upstream, &engine, &url).await {
            Ok(true) => info!("new timetable in service"),
            Ok(false) => {}
            Err(error) => warn!(%error, "timetable not updated, the current one stays"),
        }
        tokio::time::sleep(Duration::from_secs(3_600)).await;
    }
}

/// Downloads the archive unless it is one of `known`. Returns the file and its
/// ETag.
async fn download(
    upstream: &Upstream,
    url: &str,
    known: &str,
    dir: &Path,
) -> Result<Option<(PathBuf, Option<String>)>> {
    let mut response = upstream.get(url, Some(known).filter(|k| !k.is_empty())).await?;
    match response.status() {
        StatusCode::NOT_MODIFIED => return Ok(None),
        StatusCode::OK => {}
        status => bail!("upstream answered {status}"),
    }
    let etag = header(&response, ETAG);
    let path = dir.join("static.download");
    let mut file = tokio::fs::File::create(&path).await?;
    let mut size = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(reqwest::Error::without_url)? {
        size += chunk.len() as u64;
        ensure!(size <= MAX_STATIC_BYTES, "archive too large");
        file.write_all(&chunk).await?;
    }
    file.sync_all().await?;
    Ok(Some((path, etag)))
}

/// First archive of a new installation, when none was provided.
pub async fn first_archive(config: &crate::config::Config) -> Result<PathBuf> {
    let upstream = Upstream { client: client()?, key: config.partner_key.0.clone() };
    let dir = config.data_dir.join(UPDATE_DIR);
    tokio::fs::create_dir_all(&dir).await?;
    let url = static_url(config.upstream_url.trim_end_matches('/'));
    let (path, _) = download(&upstream, &url, "", &dir).await?.context("no archive received")?;
    let archive = dir.join("static.zip");
    tokio::fs::rename(path, &archive).await?;
    Ok(archive)
}

fn static_url(base: &str) -> String {
    format!("{base}/gtfs/feed/tec/static")
}

/// ETag of an archive that could not be used, if that was recent.
fn rejected_etag(note: &str, now: i64) -> Option<&str> {
    let (time, etag) = note.split_once('\n')?;
    (0..REJECTED_SECONDS).contains(&(now - time.parse::<i64>().ok()?)).then_some(etag)
}

async fn update_static(
    app: &Arc<App>,
    upstream: &Upstream,
    engine: &Arc<Mutex<Engine>>,
    url: &str,
) -> Result<bool> {
    let dir: PathBuf = app.config.data_dir.join(UPDATE_DIR);
    tokio::fs::create_dir_all(&dir).await?;
    let (etag_file, rejected_file) = (dir.join("static.etag"), dir.join("static.rejected"));
    let current = tokio::fs::read_to_string(&etag_file).await.ok();
    let note = tokio::fs::read_to_string(&rejected_file).await.unwrap_or_default();
    // The archive in service, and the one that was refused lately.
    let known: Vec<&str> =
        current.as_deref().into_iter().chain(rejected_etag(&note, real_now())).collect();
    let Some((archive, etag)) = download(upstream, url, &known.join(", "), &dir).await? else {
        return Ok(false);
    };
    // Without conditional requests the server may send again what was refused.
    if etag.as_deref().is_some_and(|etag| known.contains(&etag)) {
        return Ok(false);
    }
    if let Err(error) = install(app, engine, &dir, &archive).await {
        // The download was complete: the archive itself is bad.
        if let Some(etag) = etag {
            tokio::fs::write(&rejected_file, format!("{}\n{etag}", real_now())).await?;
        }
        return Err(error);
    }
    if let Some(etag) = etag {
        tokio::fs::write(&etag_file, etag).await?;
    }
    let _ = tokio::fs::remove_file(rejected_file).await;
    Ok(true)
}

/// Converts an archive, checks it and puts it in service.
async fn install(
    app: &Arc<App>,
    engine: &Arc<Mutex<Engine>>,
    dir: &Path,
    archive: &Path,
) -> Result<()> {
    let candidate = dir.join("candidate.bin");
    build_in_child(archive, &candidate).await?;
    let (archive, stored) = (archive.to_owned(), dir.join("static.zip"));
    let current = app.config.data_dir.join("timetable.bin");
    let (app, engine) = (app.clone(), engine.clone());
    let today = crate::time::local_day(app.clock.now());
    tokio::task::spawn_blocking(move || -> Result<()> {
        let new = snapshot::load(&candidate)?;
        check_replacement(&app.state().timetable, &new, today)?;
        // Keep the previous version, to go back by hand if needed.
        let _ = std::fs::rename(&current, current.with_extension("previous"));
        std::fs::rename(&candidate, &current).context("cannot replace the snapshot")?;
        std::fs::rename(archive, stored)?;
        let mut engine = engine.lock().unwrap_or_else(|e| e.into_inner());
        engine.set_timetable(Arc::new(new));
        app.publish(engine.refresh(app.clock.now()));
        Ok(())
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{DAY, line_timetable};

    #[test]
    fn backoff_grows_and_is_capped() {
        let period = Duration::from_secs(15);
        let max = Duration::from_secs(120);
        assert!(backoff(period, 1, max) >= Duration::from_secs(30));
        assert!(backoff(period, 2, max) >= Duration::from_secs(60));
        assert!(backoff(period, 40, max) <= max.mul_f64(1.2));
    }

    #[test]
    fn a_refused_archive_is_remembered_for_a_day() {
        let note = "1000\n\"abc\"";
        assert_eq!(rejected_etag(note, 1_500), Some("\"abc\""));
        assert_eq!(rejected_etag(note, 1_000 + REJECTED_SECONDS), None);
        assert_eq!(rejected_etag("", 0), None);
    }

    #[test]
    fn a_truncated_timetable_is_refused() {
        let old = line_timetable();
        let mut new = line_timetable();
        assert!(check_replacement(&old, &new, DAY).is_ok());
        assert!(check_replacement(&old, &new, DAY + 100).is_err());
        new.trips.truncate(1);
        assert!(check_replacement(&old, &new, DAY).is_err());
    }
}
