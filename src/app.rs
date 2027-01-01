//! Shared state of the server.

use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use anyhow::Result;
use arc_swap::ArcSwap;
use tokio::sync::{Semaphore, watch};
use tracing::warn;

use crate::carriers::Registry;
use crate::carriers::model::FeedKind;
use crate::carriers::pulse::Pulse;
use crate::core::clock::Clock;
use crate::core::config::Config;
use crate::core::context::Core;
use crate::core::database::Database;
use crate::core::http::cached::Packed;
use crate::core::limits::rate::SocketCount;
use crate::core::limits::slots::Slots;
use crate::modules::accounts::credentials::Tokens;
use crate::modules::addresses::AddressBook;
use crate::modules::api_tokens::usage::Meter;
use crate::modules::boards::screens::{Displays, Shared};
use crate::modules::boards::televisions::codes::Codes;
use crate::modules::detours::Detours;
use crate::modules::history::recorder::History;
use crate::modules::mail::service::Post;
use crate::modules::network::search::SearchIndex;
use crate::modules::network_statistics::NetworkStatistics;
use crate::modules::notifications::push::PushSender;
use crate::modules::open_data::PunctualityBook;
use crate::modules::pages::book::PageBook;
use crate::modules::planner::service::Planners;
use crate::modules::reports::crowding::Board;
use crate::modules::statistics::Stats;
use crate::modules::statistics::area::ZoneCache;
use crate::modules::tickets::model::{self as tickets, TicketBook};
use crate::modules::traffic::Traffic;
use crate::modules::vehicles::engine::Engine;
use crate::modules::vehicles::model::LiveState;
use crate::timetable::Timetable;

pub struct App {
    core: Arc<Core>,
    live: ArcSwap<LiveState>,
    /// Generation of the last published state; wakes the sockets.
    pub refreshed: watch::Sender<u64>,
    pub board: Arc<Board>,
    pub history: History,
    pub punctuality: PunctualityBook,
    pub stats: Stats,
    pub detours: Detours,
    pub network_statistics: NetworkStatistics,
    pub traffic: Traffic,
    pub tokens: Arc<Tokens>,
    /// The e-mails.
    pub post: Post,
    /// What the holders of API tokens use.
    pub api_meter: Meter,
    pub push: Box<dyn PushSender>,
    pub sockets: AtomicUsize,
    pub sockets_per_ip: SocketCount,
    /// The carriers in service.
    pub carriers: Registry,
    /// Who looks at each of them, and how often it is read.
    pub pulse: Pulse,
    pub tickets: TicketBook,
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
    /// One question at a time about the statistics of the network, apart from the
    /// zones and the dashboards.
    pub statistics_slots: Slots,
    /// Lists built from the whole timetable: lines, departures of a large station.
    pub list_slots: Slots,
    /// Boards of the screens, apart from what the app asks for.
    pub board_slots: Slots,
    pub board_answers: Shared,
    /// The screens that are on.
    pub displays: Displays,
    /// The televisions that show a code.
    pub television_codes: Codes,
    /// Reads every name of the network: some milliseconds of work.
    pub search_slots: Slots,
    pub search_index: SearchIndex,
    pub zone_cache: ZoneCache,
    /// Every app asks for all the lines when it starts.
    pub routes_answer: Packed,
    /// Pages for search engines.
    pub pages: PageBook,
}

/// `app.config`, `app.clock`, `app.limiter`, `app.store(..)` and the other shared
/// foundations are reached directly.
impl Deref for App {
    type Target = Core;

    fn deref(&self) -> &Core {
        &self.core
    }
}

impl App {
    pub fn new(
        config: Config,
        clock: Clock,
        timetable: Arc<Timetable>,
        database: Arc<Database>,
        push: Box<dyn PushSender>,
    ) -> Result<(Arc<Self>, Engine)> {
        let carriers = Registry::enabled(&config.carriers)?;
        Self::with_carriers(config, clock, timetable, database, push, carriers)
    }

    pub fn with_carriers(
        config: Config,
        clock: Clock,
        timetable: Arc<Timetable>,
        database: Arc<Database>,
        push: Box<dyn PushSender>,
        carriers: Registry,
    ) -> Result<(Arc<Self>, Engine)> {
        let board = Arc::new(Board::default());
        let engine = Engine::new(timetable, board.clone(), &carriers);
        // Replayed samples never mix with what was really measured.
        let recorded = config.recorded_dir();
        let app = Self {
            live: ArcSwap::new(engine.state()),
            refreshed: watch::Sender::new(0),
            board,
            history: History::open(&recorded.join("history"), clock.now())?,
            stats: Stats::open(&recorded.join("stats"), clock.now())?,
            network_statistics: NetworkStatistics::open(
                &recorded.join("network-statistics"),
                clock.now(),
            )?,
            detours: Detours::open(&recorded.join("detours"), config.is_demo())?,
            traffic: Traffic::open(
                config.traffic,
                (!config.is_demo()).then(|| recorded.join("traffic")).as_deref(),
            )?,
            punctuality: PunctualityBook::default(),
            tokens: Arc::new(Tokens::new(&config.jwt_secret.0)?),
            post: Post::open(&config, &database)?,
            api_meter: Meter::default(),
            push,
            sockets: AtomicUsize::new(0),
            sockets_per_ip: SocketCount::default(),
            tickets: tickets::load(&carriers, &config.carriers_dir)?,
            pulse: Pulse::new(&carriers),
            carriers,
            planners: Planners::new(config.workers),
            addresses: AddressBook::new(config.address_index.clone()),
            address_slots: Slots::new(2),
            password_slots: Slots::new(2),
            image_slots: Slots::new(1),
            uploads: Semaphore::new(8),
            statistics_slots: Slots::new(1),
            list_slots: Slots::new(2),
            board_slots: Slots::new(1),
            board_answers: Shared::default(),
            displays: Displays::default(),
            television_codes: Codes::default(),
            search_slots: Slots::new(2),
            search_index: SearchIndex::default(),
            zone_cache: ZoneCache::default(),
            routes_answer: Packed::default(),
            pages: PageBook::default(),
            core: Arc::new(Core::new(config, clock, database)),
        };
        Ok((Arc::new(app), engine))
    }

    /// The part of the state that does not depend on any module.
    pub fn core(&self) -> Arc<Core> {
        self.core.clone()
    }

    pub fn state(&self) -> Arc<LiveState> {
        self.live.load_full()
    }

    /// Makes a new state visible, records it and wakes the sockets. Blocking.
    pub fn publish(&self, state: Arc<LiveState>) {
        self.live.store(state.clone());
        // Before the sockets wake: what they tell is up to date.
        self.detours.observe(&state, &self.carriers, self.clock.now());
        self.refreshed.send_replace(state.generation);
        self.board.purge(self.clock.now());
        if let Err(error) = self.history.record(&state) {
            warn!(%error, "history not recorded");
        }
        let now = self.clock.now();
        // The state is published even when the operator does not answer.
        let is_watching =
            state.feeds.iter().any(|f| f.kind == FeedKind::TripUpdates && f.is_fresh(now));
        if !self.config.is_demo()
            && let Err(error) = self.stats.tick(now, is_watching)
        {
            warn!(%error, "statistics not written");
        }
    }

    pub fn photo_dir(&self) -> PathBuf {
        self.config.data_dir.join("photos")
    }

    pub fn open_dir(&self) -> PathBuf {
        self.config.recorded_dir().join("open")
    }
}
