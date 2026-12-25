//! Periodic work: when it runs, and in which order. What it does belongs to the
//! modules.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Result, ensure};
use tokio::task::JoinSet;
use tokio::time::MissedTickBehavior;
use tracing::{info, warn};

use crate::app::App;
use crate::core::clock::real_now;
use crate::core::config::TrafficMode;
use crate::core::database::{Database, Result as StoreResult, StoreError};
use crate::core::time::local_day;
use crate::modules::mail::service as mail;
use crate::modules::notifications::notify;
use crate::modules::open_data;
use crate::modules::photos::images;
use crate::modules::photos::service::delete_files;
use crate::modules::reports::service::settle_points;
use crate::modules::traffic::service as traffic;
use crate::modules::{admin, api_tokens, commute_alerts, organisations};

fn interval(seconds: u64) -> tokio::time::Interval {
    let mut interval = tokio::time::interval(Duration::from_secs(seconds));
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    interval
}

/// None of the tasks ends by itself: when one does, the service must stop.
/// Dropping the set stops them all.
pub fn start(app: &Arc<App>) -> JoinSet<()> {
    let mut tasks = JoinSet::new();
    let notifier = app.clone();
    tasks.spawn(async move {
        let mut ticks = interval(30);
        loop {
            ticks.tick().await;
            notifier.planners.rest();
            // First: it says more than a favourite about the same trip.
            if let Err(error) = commute_alerts::round::tick(&notifier).await {
                warn!(%error, "commutes not watched");
            }
            if let Err(error) = notify::tick(&notifier).await {
                warn!(%error, "notifications not sent");
            }
        }
    });
    if app.config.traffic != TrafficMode::Off {
        tasks.spawn(traffic::follow(app.clone()));
    }
    if app.post.is_on() {
        tasks.spawn(mail::deliver(app.clone()));
    }
    let keeper = app.clone();
    tasks.spawn(async move {
        let mut ticks = interval(600);
        // The first tick is immediate: leave time to receive a first feed.
        tokio::time::sleep(Duration::from_secs(20)).await;
        loop {
            ticks.tick().await;
            if let Err(error) = maintain(&keeper).await {
                warn!(%error, "maintenance not complete");
            }
        }
    });
    tasks
}

/// Steps that do not depend on one another: one that fails is written in the log
/// and does not keep the next ones from running.
struct Steps {
    app: Arc<App>,
    failed: Vec<&'static str>,
}

impl Steps {
    fn note<T>(&mut self, name: &'static str, result: Result<T>) -> Option<T> {
        result
            .inspect_err(|error| {
                warn!(step = name, error = %format_args!("{error:#}"), "maintenance step failed");
                self.failed.push(name);
            })
            .ok()
    }

    /// Runs a step on a blocking thread. A panic only ends the step.
    async fn run<T: Send + 'static>(
        &mut self,
        name: &'static str,
        work: impl FnOnce(&App, &Database) -> Result<T> + Send + 'static,
    ) -> Option<T> {
        let app = self.app.clone();
        let result = self.app.store(move |store| Ok(work(&app, store)?)).await;
        self.note(name, result.map_err(Into::into))
    }
}

/// Moves the statistics of the network on.
pub async fn save_network_statistics(app: &Arc<App>) -> Result<()> {
    // A replay shows made-up history: its trips are not added to it.
    if app.config.is_demo() {
        return Ok(());
    }
    let shared = app.clone();
    let work = move || shared.network_statistics.flush(shared.clock.now());
    tokio::task::spawn_blocking(work).await?
}

/// Idempotent: can run at any time and any number of times. Every step is tried;
/// the error names those that failed.
pub async fn maintain(app: &Arc<App>) -> Result<()> {
    app.limiter.purge();
    app.television_codes.sweep(real_now());
    let mut steps = Steps { app: app.clone(), failed: Vec::new() };
    // What must disappear goes first: it also makes room on a full disk.
    purge(&mut steps).await;
    save(&mut steps).await;
    let failed = steps.failed;
    ensure!(failed.is_empty(), "failed steps: {}", failed.join(", "));
    Ok(())
}

/// With the time and the day.
type Purge = fn(&Database, i64, i32) -> StoreResult<()>;

async fn purge(steps: &mut Steps) {
    let network_now = steps.app.clock.now();
    let oldest = network_now - steps.app.config.history_days * 86_400;
    let removed = steps.run("purge of the history", move |app, _| app.history.purge(oldest)).await;
    if let Some(removed) = removed.filter(|count| *count > 0) {
        info!(removed, "history blocks past retention removed");
    }
    steps
        .run("purge of the statistics", move |app, _| {
            app.stats.purge(local_day(network_now), app.config.history_days)
        })
        .await;

    let now = real_now();
    let today = local_day(now);
    let purges: [(&'static str, Purge); 12] = [
        ("purge of the sessions", |s, now, today| s.purge_accounts(now, today)),
        ("purge of the API tokens", |s, now, today| s.purge_api_access(now, today)),
        ("purge of the notifications", |s, _, today| s.purge_notifications(today)),
        ("purge of the commute alerts", |s, now, _| s.purge_commute_news(now)),
        ("purge of the confirmations", |s, _, today| s.purge_confirmations(today)),
        ("purge of the moderation log", |s, now, _| s.purge_moderation_log(now)),
        ("purge of the requests to take part", |s, now, _| s.purge_contributions(now)),
        ("purge of the requests of administrations", |s, now, _| {
            s.purge_administration_requests(now)
        }),
        ("purge of the display links", |s, now, today| s.purge_board_links(now, today)),
        ("purge of the televisions", |s, now, today| s.purge_televisions(now, today)),
        ("purge of the e-mails", |s, now, _| s.purge_mail(now)),
        ("purge of the log of the admins", |s, now, today| s.purge_admin(now, today)),
    ];
    for (name, work) in purges {
        steps.run(name, move |_, store| Ok(work(store, now, today)?)).await;
    }
    let photos = steps.run("purge of the photos", move |_, s| Ok(s.purge_photos(now)?)).await;
    delete(steps, photos).await;
    let photos = steps
        .run("purge of the accounts", move |app, store| {
            let mut photos = Vec::new();
            let inactive = app.config.inactive_account_days;
            if inactive > 0 {
                for id in store.inactive_users(today - inactive as i32)? {
                    match store.delete_user(&id) {
                        // The last admin stays: nobody could manage the accounts.
                        Err(StoreError::Conflict) => {}
                        deleted => photos.extend(deleted?),
                    }
                }
            }
            Ok(photos)
        })
        .await;
    delete(steps, photos).await;
    steps
        .run("compaction of the database", |_, store| {
            anyhow::ensure!(store.compact()?, "a reader is in the way, tried again later");
            Ok(())
        })
        .await;
    let orphans = steps.run("search for lost photo files", orphans).await;
    delete(steps, orphans).await;
}

async fn save(steps: &mut Steps) {
    let app = steps.app.clone();
    let now = app.clock.now();
    let saved = save_network_statistics(&app).await;
    steps.note("statistics of the network", saved);
    steps
        .run("statistics", |app, _| if app.config.is_demo() { Ok(()) } else { app.stats.flush() })
        .await;
    steps.run("use of the API", |app, s| Ok(api_tokens::service::settle(app, s, false)?)).await;
    steps.run("totals of the day", |app, s| Ok(admin::service::settle(app, s)?)).await;
    steps
        .run("reminder of the requests", |_, s| Ok(organisations::service::remind(s, real_now())?))
        .await;
    steps.run("habits of the lines", move |app, _| app.detours.flush(now, false)).await;
    steps.run("usual speeds of the road", |app, _| app.traffic.save()).await;
    steps.run("punctuality", |app, store| Ok(app.punctuality.flush(store)?)).await;
    // A replay stays in its month, whatever the date of the computer.
    let day = local_day(now);
    // Nothing is counted in a replay, and what the table holds is not of the replay.
    if !app.config.is_demo() {
        let export =
            move |app: &App, store: &Database| open_data::export(store, &app.open_dir(), day);
        steps.run("open data", export).await;
    }
    steps.run("migration of the history", |app, _| app.history.migrate()).await;
    let oldest = now - app.config.history_days * 86_400;
    steps.run("index of the history", move |app, _| app.history.index(oldest)).await;
    let settled = settle_points(&app).await;
    steps.note("points", settled.map_err(Into::into));
}

async fn delete(steps: &mut Steps, photos: Option<Vec<String>>) {
    if let Some(photos) = photos.filter(|ids| !ids.is_empty()) {
        let deleted = delete_files(&steps.app, photos).await;
        steps.note("deletion of photo files", deleted);
    }
}

/// Photo files that no row describes any more. Files younger than a day may
/// belong to an upload in progress.
fn orphans(app: &App, store: &Database) -> Result<Vec<String>> {
    let before = SystemTime::now() - Duration::from_secs(86_400);
    let known: HashSet<String> = store.photo_ids()?.into_iter().collect();
    let found = images::orphans(&app.photo_dir(), &known, before);
    if !found.is_empty() {
        warn!(count = found.len(), "photo files without a row deleted");
    }
    Ok(found)
}
