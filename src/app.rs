//! Shared state of the server.

use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use arc_swap::ArcSwap;
use tokio::sync::{Semaphore, watch};
use tracing::warn;

use crate::addresses::AddressBook;
use crate::auth::Tokens;
use crate::clock::Clock;
use crate::config::Config;
use crate::crowding::Board;
use crate::gtfs::Timetable;
use crate::history::recorder::History;
use crate::live::engine::{Engine, LiveState};
use crate::open::PunctualityBook;
use crate::plan::raptor::Scratch;
use crate::push::PushSender;
use crate::ratelimit::{Limiter, SocketCount};
use crate::slots::Slots;
use crate::stats::Stats;
use crate::stats::area::ZoneCache;
use crate::store::{Store, StoreError};
use crate::tickets::Tickets;
use crate::transfers::Transfers;

/// An older feed means that nothing is being observed.
const FRESH_FEED: i64 = 120;

pub struct App {
    pub config: Config,
    pub clock: Clock,
    live: ArcSwap<LiveState>,
    /// Generation of the last published state; wakes the sockets.
    pub refreshed: watch::Sender<u64>,
    pub board: Arc<Board>,
    pub history: History,
    pub punctuality: PunctualityBook,
    pub stats: Stats,
    store: Arc<dyn Store>,
    pub tokens: Tokens,
    pub push: Box<dyn PushSender>,
    pub limiter: Limiter,
    pub sockets: AtomicUsize,
    pub sockets_per_ip: SocketCount,
    pub tickets: Tickets,
    pub planners: Planners,
    pub addresses: AddressBook,
    /// A search reads the whole street directory: some milliseconds of work.
    pub address_slots: Slots,
    /// Argon2 needs 19 MiB per hash.
    pub password_slots: Slots,
    /// A decoded photo takes up to 64 MB.
    pub image_slots: Slots,
    /// Uploads being received, 5 MB each.
    pub uploads: Semaphore,
    /// Large answers built in memory: history and dataset exports.
    pub bulk_slots: Slots,
    /// Large answers on their way to a reader.
    pub transfers: Transfers,
    /// Answers already built that wait for room.
    pub queue: Transfers,
    /// Reading a month of history or a year of statistics: a single reserve for
    /// zones and dashboards, whose memory adds up.
    pub reading_slots: Slots,
    pub zone_cache: ZoneCache,
}

/// Search buffers (about 7 MB each), one per simultaneous search.
pub struct Planners {
    pub slots: Slots,
    pool: Mutex<Vec<Scratch>>,
}

impl Planners {
    fn new(count: usize) -> Self {
        Self { slots: Slots::new(count), pool: Mutex::new(Vec::new()) }
    }

    pub fn with<T>(&self, timetable: &Timetable, run: impl FnOnce(&mut Scratch) -> T) -> T {
        let (stops, patterns) = (timetable.stops.len(), timetable.patterns.len());
        let taken = self.pool.lock().unwrap_or_else(|e| e.into_inner()).pop();
        let mut scratch = taken
            .filter(|s| s.fits(stops, patterns))
            .unwrap_or_else(|| Scratch::new(stops, patterns));
        let result = run(&mut scratch);
        self.pool.lock().unwrap_or_else(|e| e.into_inner()).push(scratch);
        result
    }
}

impl App {
    pub fn new(
        config: Config,
        clock: Clock,
        timetable: Arc<Timetable>,
        store: Arc<dyn Store>,
        push: Box<dyn PushSender>,
    ) -> Result<(Arc<Self>, Engine)> {
        let board = Arc::new(Board::default());
        let engine = Engine::new(timetable, board.clone());
        // Replayed samples never mix with what was really measured.
        let recorded = config.recorded_dir();
        let app = Self {
            live: ArcSwap::new(engine.state()),
            refreshed: watch::Sender::new(0),
            board,
            history: History::open(&recorded.join("history"))?,
            stats: Stats::open(&recorded.join("stats"), clock.now())?,
            clock,
            punctuality: PunctualityBook::default(),
            store,
            tokens: Tokens::new(&config.jwt_secret.0)?,
            push,
            limiter: Limiter::new(config.rate_factor),
            sockets: AtomicUsize::new(0),
            sockets_per_ip: SocketCount::default(),
            tickets: Tickets::load(config.tickets_file.as_deref())?,
            planners: Planners::new(config.workers),
            addresses: AddressBook::new(config.address_index.clone()),
            address_slots: Slots::new(2),
            password_slots: Slots::new(2),
            image_slots: Slots::new(1),
            uploads: Semaphore::new(8),
            bulk_slots: Slots::new(3),
            transfers: Transfers::new(32 << 20),
            queue: Transfers::new(8 << 20),
            reading_slots: Slots::new(2),
            zone_cache: ZoneCache::default(),
            config,
        };
        Ok((Arc::new(app), engine))
    }

    pub fn state(&self) -> Arc<LiveState> {
        self.live.load_full()
    }

    /// Makes a new state visible, records it and wakes the sockets. Blocking.
    pub fn publish(&self, state: Arc<LiveState>) {
        self.live.store(state.clone());
        self.refreshed.send_replace(state.generation);
        self.board.purge(self.clock.now());
        if let Err(error) = self.history.record(&state) {
            warn!(%error, "history not recorded");
        }
        let now = self.clock.now();
        // The state is published even when the operator does not answer.
        let is_watching = now - state.feed_time <= FRESH_FEED;
        if !self.config.is_demo()
            && let Err(error) = self.stats.tick(now, is_watching)
        {
            warn!(%error, "statistics not written");
        }
    }

    /// Runs database work on a blocking thread.
    pub async fn store<T, F>(&self, work: F) -> std::result::Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&dyn Store) -> crate::store::Result<T> + Send + 'static,
    {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || work(&*store))
            .await
            .map_err(|_| StoreError::Other(anyhow!("database task failed")))?
    }

    pub fn photo_dir(&self) -> PathBuf {
        self.config.data_dir.join("photos")
    }

    pub fn open_dir(&self) -> PathBuf {
        self.config.data_dir.join("open")
    }

    pub fn dataset_date(&self) -> String {
        crate::time::format_day(self.state().timetable.dataset_day)
    }

    /// Mention required by the licence. The date follows the loaded dataset.
    pub fn attribution(&self) -> String {
        format!("Source: LETEC – Open Data – {}", self.dataset_date())
    }
}
