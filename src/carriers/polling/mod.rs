//! Reads the feeds of all the carriers. One poller per deployment: the quota is
//! shared. Each carrier has its own task, so that the silence of one never makes
//! the others wait.

mod archive;
mod budget;
mod library;
mod rhythm;
mod schedule;
#[cfg(test)]
mod simulation;
#[cfg(test)]
mod tests;
mod upstream;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use anyhow::{Result, ensure};
use tokio::sync::Notify;
use tokio::time::Instant;
use tracing::{error, info, warn};

use super::model::{Context, FeedKind, FeedSpec, Realtime};
use super::{Carrier, Decoder, Registry};
use crate::app::App;
use crate::core::clock::real_now;
use crate::core::config::Refresh;
use crate::modules::vehicles::engine::Engine;
use crate::timetable::naming::hash64;
use archive::watch_static;
use budget::Budget;
pub use library::prepare;
use schedule::Source;
pub use upstream::client;
use upstream::{Fetched, Upstream, backoff};

/// After an answer that refuses the key. Somebody must correct it.
const REFUSED_SECONDS: f64 = 900.0;
/// Positions without a date that stay the same for so long are not live any more.
const SILENT_SECONDS: f64 = 300.0;
/// Longest sleep before the plan is made again.
const LONGEST_SLEEP: f64 = 30.0;
/// A whole feed must arrive within this many seconds, however slowly it drips:
/// the feeds of a carrier are read one after the other.
const FETCH_TIMEOUT: u32 = 30;
/// Seconds between two publications when no feed brings anything. Vehicles must
/// turn stale and disappear even then.
const PUBLISH_PERIOD: u32 = 18;
/// Longest rest after a publication, which wakes every socket. Shorter when the
/// positions are wanted faster.
const PUBLISH_SPACING: u32 = 8;

/// The clock of an operator may be a little ahead of ours.
const AHEAD_SECONDS: i64 = 300;

/// What the tasks of the carriers have in common.
struct Shared {
    app: Arc<App>,
    engine: Mutex<Engine>,
    upstream: Upstream,
    budget: Budget,
    /// Something new is worth showing.
    news: Notify,
    /// Said once, until a request is accepted.
    key_refused: AtomicBool,
    clock: Ticker,
    /// The unit of every period, so that tests can run faster.
    second: Duration,
}

/// The time of the poller, in seconds since 1970, faster in the tests.
struct Ticker {
    started: Instant,
    first: f64,
    second: Duration,
}

fn wall_time() -> f64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

impl Ticker {
    fn new(second: Duration) -> Self {
        Self { started: Instant::now(), first: wall_time(), second }
    }

    fn now(&self) -> f64 {
        if self.second == Duration::from_secs(1) {
            // Follows the corrections of the clock of the computer.
            return wall_time();
        }
        self.first + self.started.elapsed().div_duration_f64(self.second)
    }
}

impl Shared {
    fn engine(&self) -> MutexGuard<'_, Engine> {
        self.engine.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.app.config.upstream_url.trim_end_matches('/'))
    }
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

/// Applies one downloaded feed, and returns its date. Blocking.
fn apply(shared: &Shared, carrier: &dyn Carrier, spec: &FeedSpec, feed: Realtime) -> Result<i64> {
    let (app, profile) = (&shared.app, carrier.profile());
    let (now, feed_time) = (app.clock.now(), feed.feed_time());
    // An error page can come with status 200 and parse as a feed without entities.
    ensure!(feed_time > 0, "no feed header");
    let mut engine = shared.engine();
    // Shown as fresh until then, it would also keep the true ones out.
    ensure!(feed_time <= now + AHEAD_SECONDS, "dated in the future");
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
    Ok(feed_time)
}

pub async fn run(app: Arc<App>, engine: Engine) -> Result<()> {
    run_at(app, engine, Duration::from_secs(1)).await
}

/// `second` is the unit of every period, so that tests can run faster.
pub async fn run_at(app: Arc<App>, engine: Engine, second: Duration) -> Result<()> {
    let count = app.config.data_dir.join("requests");
    let clock = Ticker::new(second);
    let (limit, carriers) = (app.config.daily_requests, app.carriers.iter().count() as u32);
    let shared = Arc::new(Shared {
        upstream: Upstream { client: client()?, key: app.config.partner_key.0.clone() },
        budget: Budget::open(count, limit, carriers, clock.now()),
        engine: Mutex::new(engine),
        news: Notify::new(),
        key_refused: AtomicBool::new(false),
        clock,
        app,
        second,
    });
    let periods = &shared.app.config.refresh;
    check_names(&shared.app.carriers, periods)?;
    let mut followed = Vec::new();
    for carrier in shared.app.carriers.iter() {
        let id = carrier.profile().id;
        let measured = carrier.profile().capabilities.measured_positions;
        // In the order of the list: delays first, so that the first positions
        // already have them.
        let source = |spec: &FeedSpec| {
            let set = periods.feeds.iter().find(|(c, k, _)| c == id && k == spec.kind.name());
            let is_live = measured && spec.kind == FeedKind::Positions;
            Source::new(*spec, is_live, periods.live, set.map(|s| s.2), &shared.budget)
        };
        followed.push((carrier, carrier.feeds().iter().map(source).collect::<Vec<_>>()));
    }
    shared.app.pulse.set_on_demand(shared.budget.is_tiny());
    announce(&shared);
    let mut tasks = tokio::task::JoinSet::new();
    for (carrier, sources) in followed {
        tasks.spawn(follow(shared.clone(), carrier, sources));
    }
    tasks.spawn(watch_static(shared.clone()));
    tasks.spawn(publish(shared.clone()));
    // None of them ends by itself; dropping the set stops them all.
    match tasks.join_next().await {
        Some(result) => Ok(result?),
        None => Ok(()),
    }
}

/// A mistake in the settings stops the service at once.
fn check_names(carriers: &Registry, refresh: &Refresh) -> Result<()> {
    for (carrier, kind, _) in &refresh.feeds {
        // One that is not in service may stay in the settings.
        let all = Registry::enabled(&[])?;
        let known = carriers.get(carrier).or_else(|| all.get(carrier));
        let is_feed = known.is_some_and(|c| c.feeds().iter().any(|f| f.kind.name() == kind));
        ensure!(is_feed, "FEED_REFRESH_SECONDS: no feed {carrier}:{kind}");
    }
    Ok(())
}

/// Says at the start what the allowance gives.
fn announce(shared: &Shared) {
    let config = &shared.app.config;
    if config.partner_key.0.is_empty() {
        warn!(
            requests_a_day = config.daily_requests,
            "no BMC_PARTNER_KEY: the platform accepts about 100 requests a day without a key. \
             Real time is shown for some minutes at a time, then the timetable"
        );
    }
    let (least, wished) = shared.budget.wanted();
    let (least, wished) = (least.ceil() as u32, wished.ceil() as u32);
    let allowance = config.daily_requests;
    let setting = config.refresh.live;
    let share = (f64::from(allowance) / f64::from(wished) * 100.0).min(100.0).round();
    if allowance < least {
        warn!(
            allowance,
            least,
            wished,
            "DAILY_REQUESTS is too small for regular measures: feeds are read only while \
             somebody looks; statistics, detours and traffic will have holes"
        );
    } else {
        info!(
            allowance,
            wished,
            live_refresh_seconds = setting,
            hours_a_day_at_full_pace = share * 0.24,
            "pace of the feeds: positions every minute at least, faster while somebody looks"
        );
    }
}

/// Reads the feeds of one carrier, forever.
async fn follow(shared: Arc<Shared>, carrier: &'static dyn Carrier, mut sources: Vec<Source>) {
    let decoder: SharedDecoder = Arc::new(Mutex::new(carrier.decoder()));
    let Some(beat) = shared.app.pulse.of(carrier.profile().id) else { return };
    let mut states: Vec<FeedState> = sources.iter().map(|_| FeedState::default()).collect();
    loop {
        let (now, is_watched) = (shared.clock.now(), beat.is_watched(real_now()));
        let due = |s: &mut Source| s.due(&shared.budget, is_watched, now);
        let dues: Vec<f64> = sources.iter_mut().map(due).collect();
        for source in &sources {
            let period = source.interval(&shared.budget, now);
            let is_new = beat.set_period(source.spec.kind, period);
            if is_new && moves_vehicles(carrier, source.spec.kind) {
                let period = period.map_or(i64::MAX, |p| p as i64);
                shared.engine().feeds(carrier.profile().id).set_period(period);
            }
        }
        let first = dues.iter().copied().enumerate().min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((at, due)) = first else { return };
        if due > now {
            // Not longer: what is left, and who looks, changes meanwhile.
            let wait = shared.second.mul_f64((due - now).min(LONGEST_SLEEP));
            let _ = tokio::time::timeout(wait, beat.woken.notified()).await;
            continue;
        }
        let source = &mut sources[at];
        if source.asked(&shared.budget, now) {
            read(&shared, carrier, &decoder, source, &mut states[at], now).await;
        }
    }
}

/// What is known of the last answer of a feed.
#[derive(Default)]
struct FeedState {
    etag: Option<String>,
    /// Digest of the last answer that was understood.
    digest: u64,
    changed: f64,
}

/// One request for one feed, and what follows from the answer.
async fn read(
    shared: &Arc<Shared>,
    carrier: &'static dyn Carrier,
    decoder: &SharedDecoder,
    source: &mut Source,
    state: &mut FeedState,
    now: f64,
) {
    let (id, spec, second) = (carrier.profile().id, source.spec, shared.second);
    let url = shared.url(spec.path);
    let fetch = shared.upstream.fetch(&url, state.etag.as_deref(), spec.max_bytes);
    let result = match tokio::time::timeout(second * FETCH_TIMEOUT, fetch).await {
        Ok(result) => result,
        Err(_) => Err(anyhow::anyhow!("too slow")),
    };
    if !matches!(result, Ok(Fetched::Refused) | Err(_)) {
        shared.key_refused.store(false, Ordering::Relaxed);
    }
    match result {
        Ok(Fetched::Unchanged) => unchanged(shared, carrier, source, state, now),
        Ok(Fetched::Body { bytes, etag }) => {
            let digest = hash64(&bytes);
            if state.digest == digest {
                state.etag = etag;
                return unchanged(shared, carrier, source, state, now);
            }
            let work = (shared.clone(), decoder.clone());
            let applied = tokio::task::spawn_blocking(move || {
                let (shared, decoder) = work;
                let feed = decode(&shared, &decoder, &spec, &bytes)?;
                apply(&shared, carrier, &spec, feed)
            });
            match applied.await.map_err(Into::into).flatten() {
                Ok(time) => {
                    (state.etag, state.digest, state.changed) = (etag, digest, now);
                    source.found(now, spec.dated.then_some(time as f64));
                    if moves_vehicles(carrier, spec.kind) {
                        shared.news.notify_one();
                    }
                }
                // A feed that could not be parsed must be downloaded again.
                Err(error) => {
                    source.missed(now);
                    warn!(carrier = id, feed = ?spec.kind, %error, "feed not understood");
                }
            }
        }
        Ok(Fetched::Limited(wait)) => {
            let seconds = wait.as_secs();
            let wait = wait.as_secs_f64().max(backoff(source.usual(), source.failures + 1));
            source.failed(now, wait);
            warn!(carrier = id, feed = ?spec.kind, seconds, "upstream quota reached");
        }
        Ok(Fetched::Refused) => {
            source.failed(now, REFUSED_SECONDS);
            // Once, not for each feed.
            if !shared.key_refused.swap(true, Ordering::Relaxed) {
                let minutes = REFUSED_SECONDS / 60.0;
                let has_key = !shared.upstream.key.is_empty();
                error!(has_key, minutes, "access refused: check BMC_PARTNER_KEY; next try later");
            }
        }
        Err(error) => {
            source.failed(now, backoff(source.usual(), source.failures + 1));
            let failures = source.failures;
            warn!(carrier = id, feed = ?spec.kind, failures, %error, "feed not read");
        }
    }
}

/// The feed is the same as before.
fn unchanged(
    shared: &Shared,
    carrier: &dyn Carrier,
    source: &mut Source,
    state: &FeedState,
    now: f64,
) {
    let (app, id, kind) = (&shared.app, carrier.profile().id, source.spec.kind);
    source.missed(now);
    // Vehicles that never move are not live: their source has stopped.
    let is_alive = kind != FeedKind::Positions || now - state.changed < SILENT_SECONDS;
    if !source.spec.dated && is_alive {
        shared.engine().feeds(id).confirm(kind, app.clock.now());
    }
    if kind == FeedKind::TripUpdates && carrier.profile().capabilities.delays {
        // Nothing new to count, but this moment was observed.
        let time = shared.engine().feeds(id).time(kind);
        app.network_statistics.count(app.clock.now(), time, id, &[]);
    }
}

/// Publishes soon after each feed that moves vehicles, and at least now and then.
async fn publish(shared: Arc<Shared>) {
    let spacing = shared.app.config.refresh.live.min(PUBLISH_SPACING);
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
        tokio::time::sleep_until(last + shared.second * spacing).await;
    }
}
