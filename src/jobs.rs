//! Periodic work: notifications, points, retention, open data files.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Result, anyhow};
use tokio::time::MissedTickBehavior;
use tracing::{info, warn};

use crate::app::App;
use crate::clock::real_now;
use crate::progress::{SETTLEMENT_HOUR, settle};
use crate::store::StoreError;
use crate::time::{local_day, local_hour};

fn interval(seconds: u64) -> tokio::time::Interval {
    let mut interval = tokio::time::interval(Duration::from_secs(seconds));
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    interval
}

fn flat(error: StoreError) -> anyhow::Error {
    match error {
        StoreError::Conflict => anyhow!("conflict"),
        StoreError::Other(error) => error,
    }
}

pub fn start(app: &Arc<App>) {
    let notifier = app.clone();
    tokio::spawn(async move {
        let mut ticks = interval(30);
        loop {
            ticks.tick().await;
            if let Err(error) = crate::notify::tick(&notifier).await {
                warn!(%error, "notifications not sent");
            }
        }
    });
    let keeper = app.clone();
    tokio::spawn(async move {
        let mut ticks = interval(600);
        // The first tick is immediate: leave time to receive a first feed.
        tokio::time::sleep(Duration::from_secs(20)).await;
        loop {
            ticks.tick().await;
            if let Err(error) = maintain(&keeper).await {
                warn!(%error, "maintenance failed");
            }
        }
    });
}

/// Idempotent: can run at any time and any number of times.
pub async fn maintain(app: &Arc<App>) -> Result<()> {
    app.limiter.purge();
    let network_now = app.clock.now();
    let shared = app.clone();
    app.store(move |store| {
        shared.punctuality.flush(store)?;
        // A replay stays in its month, whatever the date of the computer.
        crate::open::export(store, &shared.open_dir(), local_day(network_now))?;
        shared.history.migrate()?;
        let oldest = network_now - shared.config.history_days * 86_400;
        let removed = shared.history.purge(oldest)?;
        if removed > 0 {
            info!(removed, "history blocks past retention removed");
        }
        shared.history.index(oldest)?;
        if !shared.config.is_demo() {
            shared.stats.flush()?;
        }
        shared.stats.purge(local_day(network_now), shared.config.history_days)?;
        Ok(())
    })
    .await
    .map_err(flat)?;
    settle_points(app).await?;

    let now = real_now();
    let today = local_day(now);
    let inactive = app.config.inactive_account_days;
    let photos = app
        .store(move |store| {
            let mut photos = store.purge(now, today)?;
            if inactive > 0 {
                for id in store.inactive_users(today - inactive as i32)? {
                    photos.extend(store.delete_user(&id)?);
                }
            }
            store.compact()?;
            Ok(photos)
        })
        .await
        .map_err(flat)?;
    delete_photo_files(app, photos).await?;
    delete_orphans(app).await
}

/// Photo files that no row describes any more. Files younger than a day may
/// belong to an upload in progress.
async fn delete_orphans(app: &Arc<App>) -> Result<()> {
    let dir = app.photo_dir();
    let before = SystemTime::now() - Duration::from_secs(86_400);
    let found = app
        .store(move |store| {
            let known: HashSet<String> = store.photo_ids()?.into_iter().collect();
            Ok(crate::photos::orphans(&dir, &known, before))
        })
        .await
        .map_err(flat)?;
    if !found.is_empty() {
        warn!(count = found.len(), "photo files without a row deleted");
    }
    delete_photo_files(app, found).await
}

pub async fn delete_photo_files(app: &Arc<App>, ids: Vec<String>) -> Result<()> {
    let dir = app.photo_dir();
    tokio::task::spawn_blocking(move || {
        for id in ids {
            crate::photos::delete_files(&dir, &id);
        }
    })
    .await?;
    Ok(())
}

/// Credits the previous service days, from 06:00 on.
pub async fn settle_points(app: &Arc<App>) -> Result<()> {
    let now = app.clock.now();
    if u32::from(local_hour(now)) < SETTLEMENT_HOUR {
        return Ok(());
    }
    let today = local_day(now);
    app.store(move |store| {
        let reports = store.reports_before(today)?;
        if reports.is_empty() {
            return Ok(());
        }
        let mut established = HashSet::new();
        for id in reports.iter().map(|r| &r.user_id).collect::<HashSet<_>>() {
            if store.user(id)?.is_some_and(|u| u.is_established(real_now())) {
                established.insert(id.clone());
            }
        }
        let (mut credits, pairs) = settle(&reports, &store.recent_confirmations()?, &established);
        for credit in &mut credits {
            // Riders who turned the game off collect nothing.
            if !store.user(&credit.user_id)?.is_some_and(|u| u.gamification) {
                credit.gain = Default::default();
            }
        }
        store.settle(&credits, &pairs, today)
    })
    .await
    .map_err(flat)
}
