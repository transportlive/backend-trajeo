//! What every request needs, whatever the module.

use std::sync::Arc;

use anyhow::anyhow;

use super::clock::Clock;
use super::config::Config;
use super::database::{Database, Result, StoreError};
use super::http::large::DOWNLOAD;
use super::limits::rate::Limiter;
use super::limits::slots::Slots;
use super::limits::transfers::Transfers;
use super::usage::Counters;

pub struct Core {
    pub config: Config,
    pub clock: Clock,
    pub limiter: Limiter,
    /// Large answers built in memory: history and dataset exports.
    pub bulk_slots: Slots,
    /// Large answers on their way to a reader.
    pub transfers: Transfers,
    /// Files on their way, read piece by piece. Apart from the answers, so that slow
    /// downloads only make other downloads wait.
    pub downloads: Transfers,
    /// Answers already built that wait for room.
    pub queue: Transfers,
    /// Reading a month of history or a year of statistics: a single reserve for
    /// zones and dashboards, whose memory adds up.
    pub reading_slots: Slots,
    /// Every request, but the probes.
    pub usage: Counters,
    database: Arc<Database>,
}

impl Core {
    pub fn new(config: Config, clock: Clock, database: Arc<Database>) -> Self {
        Self {
            limiter: Limiter::new(config.rate_factor),
            bulk_slots: Slots::new(3),
            transfers: Transfers::new(32 << 20),
            downloads: Transfers::new(8 * DOWNLOAD),
            queue: Transfers::new(8 << 20),
            reading_slots: Slots::new(2),
            usage: Counters::default(),
            config,
            clock,
            database,
        }
    }

    /// Runs database work on a blocking thread.
    pub async fn store<T, F>(&self, work: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Database) -> Result<T> + Send + 'static,
    {
        let database = self.database.clone();
        tokio::task::spawn_blocking(move || work(&database))
            .await
            .map_err(|_| StoreError::Other(anyhow!("database task failed")))?
    }
}
