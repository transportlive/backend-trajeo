//! Reads the feeds of all the carriers. One poller per deployment: the quota is
//! shared. Each carrier has its own task, so that the silence of one never makes
//! the others wait.

mod archive;
mod budget;
mod library;
#[cfg(test)]
mod tests;
mod upstream;

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Result, ensure};
use tokio::sync::Notify;
use tokio::time::Instant;
use tracing::warn;

use super::model::{Context, FeedKind, FeedSpec, Realtime};
use super::{Carrier, Decoder};
use crate::app::App;
use crate::core::clock::real_now;
use crate::modules::vehicles::engine::Engine;
use archive::watch_static;
use budget::Budget;
pub use library::prepare;
pub use upstream::client;
use upstream::{Fetched, Upstream, backoff};

/// Longest wait after errors, in seconds. Short: the map is empty meanwhile, and
/// this is still far fewer calls than when all goes well.
const MAX_BACKOFF: u32 = 120;
/// A whole feed must arrive within this many seconds, however slowly it drips:
/// the feeds of a carrier are read one after the other.
const FETCH_TIMEOUT: u32 = 30;
/// Seconds between two publications when no feed brings anything. Vehicles must
/// turn stale and disappear even then.
const PUBLISH_PERIOD: u32 = 18;
/// Shortest time between two publications: each one wakes every socket.
const PUBLISH_SPACING: u32 = 8;

/// What the tasks of the carriers have in common.
struct Shared {
    app: Arc<App>,
    engine: Mutex<Engine>,
    upstream: Upstream,
    budget: Budget,
    /// Something new is worth showing.
    news: Notify,
    /// The unit of every period, so that tests can run faster.
    second: Duration,
}

impl Shared {
    fn engine(&self) -> MutexGuard<'_, Engine> {
        self.engine.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.app.config.upstream_url.trim_end_matches('/'))
    }
}

struct Source {
    spec: FeedSpec,
    etag: Option<String>,
    failures: u32,
    due: Instant,
}

/// A decoder may remember what it saw: one for the life of the process.
type SharedDecoder = Arc<Mutex<Box<dyn Decoder>>>;

/// Does this feed put the vehicles of its carrier on the map?
fn moves_vehicles(carrier: &dyn Carrier, kind: FeedKind) -> bool {
    let measured = carrier.profile().capabilities.measured_positions;
    kind == if measured { FeedKind::Positions } else { FeedKind::TripUpdates }
}

/// Reads one feed without holding the engine: a decoder that fails in any way
/// leaves the last good state as it is. Blocking.
fn decode(
    shared: &Shared,
    decoder: &Mutex<Box<dyn Decoder>>,
    spec: &FeedSpec,
    bytes: &[u8],
) -> Result<Realtime> {
    let now = shared.app.clock.now();
    let (timetable, days) = {
        let engine = shared.engine();
        (engine.timetable.clone(), engine.days())
    };
    let context = Context { timetable: &timetable, days: &days, now };
    let mut decoder = decoder.lock().unwrap_or_else(|e| e.into_inner());
    decoder.decode(spec.kind, bytes, &context)
}

/// Applies one downloaded feed. Blocking.
fn apply(shared: &Shared, carrier: &dyn Carrier, spec: &FeedSpec, feed: Realtime) -> Result<()> {
    let (app, profile) = (&shared.app, carrier.profile());
    let (now, feed_time) = (app.clock.now(), feed.feed_time());
    // An error page can come with status 200 and parse as a feed without entities.
    ensure!(feed_time > 0, "no feed header");
    let mut engine = shared.engine();
    // A cache may serve an old copy: what we have is better.
    let current = engine.feeds(profile.id).time(spec.kind);
    ensure!(feed_time >= current || current > now, "older than what is shown");
    if let Realtime::TripUpdates(updates) = &feed
        && profile.capabilities.delays
    {
        let measures = app.punctuality.observe(profile.id, &engine.timetable, &updates.items, now);
        app.network_statistics.observe(now, feed_time, profile.id, &engine.timetable, &measures);
        app.stats.observe(now, measures);
    }
    engine.apply(profile.id, feed);
    Ok(())
}

pub async fn run(app: Arc<App>, engine: Engine) -> Result<()> {
    run_at(app, engine, Duration::from_secs(1)).await
}

/// `second` is the unit of every period, so that tests can run faster.
pub async fn run_at(app: Arc<App>, engine: Engine, second: Duration) -> Result<()> {
    let count = app.config.data_dir.join("requests");
    let shared = Arc::new(Shared {
        upstream: Upstream { client: client()?, key: app.config.partner_key.0.clone() },
        budget: Budget::open(count, app.config.daily_requests, real_now()),
        engine: Mutex::new(engine),
        news: Notify::new(),
        app,
        second,
    });
    let mut tasks = tokio::task::JoinSet::new();
    for carrier in shared.app.carriers.iter() {
        shared.budget.expect(carrier.feeds().iter().map(|f| f.period));
    }
    for carrier in shared.app.carriers.iter() {
        tasks.spawn(follow(shared.clone(), carrier));
    }
    tasks.spawn(watch_static(shared.clone()));
    tasks.spawn(publish(shared.clone()));
    // None of them ends by itself; dropping the set stops them all.
    match tasks.join_next().await {
        Some(result) => Ok(result?),
        None => Ok(()),
    }
}

/// Reads the feeds of one carrier, forever.
async fn follow(shared: Arc<Shared>, carrier: &'static dyn Carrier) {
    let id = carrier.profile().id;
    let decoder: SharedDecoder = Arc::new(Mutex::new(carrier.decoder()));
    let now = Instant::now();
    // In the order of the list: delays first, so that the first positions
    // already have them.
    let source = |spec: &FeedSpec| Source { spec: *spec, etag: None, failures: 0, due: now };
    let mut sources: Vec<Source> = carrier.feeds().iter().map(source).collect();
    while let Some(source) = sources.iter_mut().min_by_key(|s| s.due) {
        tokio::time::sleep_until(source.due).await;
        let (spec, second) = (source.spec, shared.second);
        let period = f64::from(spec.period) * shared.budget.stretch(real_now());
        let moves = moves_vehicles(carrier, spec.kind);
        if moves {
            shared.engine().feeds(id).set_period(period as i64);
        }
        let period = second.mul_f64(period);
        shared.budget.take(real_now());
        let started = Instant::now();
        let url = shared.url(spec.path);
        let fetch = shared.upstream.fetch(&url, source.etag.as_deref());
        let result = match tokio::time::timeout(second * FETCH_TIMEOUT, fetch).await {
            Ok(result) => result,
            Err(_) => Err(anyhow::anyhow!("too slow")),
        };
        let wait = match result {
            Ok(Fetched::Unchanged) => {
                source.failures = 0;
                if !spec.dated {
                    let now = shared.app.clock.now();
                    shared.engine().feeds(id).confirm(spec.kind, now);
                }
                if spec.kind == FeedKind::TripUpdates && carrier.profile().capabilities.delays {
                    // Nothing new to count, but this moment was observed.
                    let (app, time) = (&shared.app, shared.engine().feeds(id).time(spec.kind));
                    app.network_statistics.count(app.clock.now(), time, id, &[]);
                }
                period
            }
            Ok(Fetched::Limited(wait)) => {
                source.failures += 1;
                let seconds = wait.as_secs();
                warn!(carrier = id, feed = ?spec.kind, seconds, "upstream quota reached");
                wait.max(period)
            }
            Ok(Fetched::Body { bytes, etag }) => {
                source.failures = 0;
                let news = &shared.news;
                let (shared, decoder) = (shared.clone(), decoder.clone());
                let applied = tokio::task::spawn_blocking(move || {
                    let feed = decode(&shared, &decoder, &spec, &bytes)?;
                    apply(&shared, carrier, &spec, feed)
                });
                match applied.await.map_err(Into::into).flatten() {
                    Ok(()) => {
                        source.etag = etag;
                        if moves {
                            news.notify_one();
                        }
                    }
                    // A feed that could not be parsed must be downloaded again.
                    Err(error) => {
                        warn!(carrier = id, feed = ?spec.kind, %error, "feed not understood");
                    }
                }
                period
            }
            Err(error) => {
                source.failures += 1;
                let failures = source.failures;
                warn!(carrier = id, feed = ?spec.kind, failures, %error, "feed not read");
                backoff(period, failures, second * MAX_BACKOFF)
            }
        };
        source.due = started + wait;
    }
}

/// Publishes soon after each feed that moves vehicles, and at least now and then.
async fn publish(shared: Arc<Shared>) {
    let mut last = Instant::now();
    loop {
        let news = shared.news.notified();
        let _ = tokio::time::timeout_at(last + shared.second * PUBLISH_PERIOD, news).await;
        last = Instant::now();
        let shared_too = shared.clone();
        let work = tokio::task::spawn_blocking(move || {
            let (app, mut engine) = (&shared_too.app, shared_too.engine());
            app.publish(engine.refresh(app.clock.now()));
        });
        if let Err(error) = work.await {
            warn!(%error, "state not published");
        }
        tokio::time::sleep_until(last + shared.second * PUBLISH_SPACING).await;
    }
}
