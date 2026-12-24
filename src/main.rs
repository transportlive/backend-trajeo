use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use bus_backend::app::App;
use bus_backend::clock::Clock;
use bus_backend::config::{Config, FeedMode, PushMode};
use bus_backend::feed::{live, replay};
use bus_backend::gtfs::{build, snapshot};
use bus_backend::push::{ExpoSender, LogSender, PushSender};
use bus_backend::server::{self, Limits};
use bus_backend::store::Store;
use bus_backend::store::sqlite::SqliteStore;
use bus_backend::{addresses, api, jobs};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

const USAGE: &str = "usage:
  bus-backend [serve]
  bus-backend build-timetable <gtfs.zip> <timetable.bin>
  bus-backend build-addresses <openaddress-bewal.zip> <addresses.idx>
  bus-backend set-moderator <account-id> [--revoke] [--confirm]
  bus-backend healthcheck";

fn main() -> Result<()> {
    // Everything written holds personal data or secrets, or could.
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    // Default to `info`; never the request details of the libraries.
    let filter = EnvFilter::try_from_env("LOG_LEVEL").unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().json().flatten_event(true).with_env_filter(filter).init();
    match arguments[..] {
        [] | ["serve"] => {
            let config = Config::from_env()?;
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(config.workers)
                .max_blocking_threads(16)
                .thread_keep_alive(Duration::from_secs(5))
                .enable_all()
                .build()?
                .block_on(serve(config))
        }
        ["build-timetable", zip, output] => build_timetable(Path::new(zip), Path::new(output)),
        ["build-addresses", zip, output] => build_addresses(Path::new(zip), Path::new(output)),
        ["set-moderator", id, ref options @ ..]
            if options.iter().all(|o| ["--revoke", "--confirm"].contains(o)) =>
        {
            set_moderator(id, !options.contains(&"--revoke"), options.contains(&"--confirm"))
        }
        ["healthcheck"] => healthcheck(),
        _ => bail!("{USAGE}"),
    }
}

fn build_timetable(zip: &Path, output: &Path) -> Result<()> {
    // Shares the memory limit of the server: if it runs out, this process goes.
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
    let started = Instant::now();
    let (mut timetable, report) = build::build(&mut build::ZipSource::new(zip)?)?;
    snapshot::save(&mut timetable, output)?;
    info!(
        ms = started.elapsed().as_millis() as u64,
        version = timetable.version,
        trips = report.trips,
        skipped_trips = report.skipped_trips,
        "timetable built"
    );
    Ok(())
}

/// Builds next to the target, then takes its place: a server that reads the old
/// file finishes with it and opens the new one.
fn build_addresses(zip: &Path, output: &Path) -> Result<()> {
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
    let started = Instant::now();
    let temporary = output.with_extension("new");
    let report = addresses::build::from_zip(zip, &temporary)?;
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |m| m.len());
    let (new, old) = (size(&temporary), size(output));
    if new < old / 10 * 9 {
        // A sudden loss of addresses means a broken export.
        std::fs::remove_file(&temporary)?;
        bail!("the new index is much smaller ({new} bytes for {old}): the old one stays");
    }
    std::fs::rename(&temporary, output)?;
    info!(
        ms = started.elapsed().as_millis() as u64,
        bytes = new,
        addresses = report.addresses,
        streets = report.streets,
        "address index built"
    );
    Ok(())
}

/// Addresses are not verified, so anyone could have registered the one of the
/// future moderator: the account id, shown in the app to its owner, is required,
/// and the account is displayed before anything changes.
fn set_moderator(id: &str, moderator: bool, confirmed: bool) -> Result<()> {
    ensure!(!id.contains('@'), "give the account id (GET /v1/me), not an email address");
    let config = Config::from_env()?;
    let store =
        SqliteStore::open(&config.data_dir.join("bus.db")).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let user = store.user(id).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let user = user.context("no account with this id")?;
    let (name, domain) = user.email.split_once('@').unwrap_or_default();
    let email = format!("{}***@{domain}", name.chars().take(2).collect::<String>());
    let created = bus_backend::time::format_day(bus_backend::time::local_day(user.created_at));
    println!("{} | {email} | created {created}", user.display_name);
    if !confirmed {
        println!("Nothing changed. Check with this person, then run again with --confirm.");
        return Ok(());
    }
    store.set_moderator(id, moderator).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    warn!(account = id, moderator, "moderator role changed");
    Ok(())
}

/// The image has no shell and no curl: the binary checks itself.
fn healthcheck() -> Result<()> {
    let port = Config::from_env()?.listen.port();
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
    let mut answer = [0; 12];
    stream.read_exact(&mut answer)?;
    ensure!(answer.ends_with(b"200"), "unhealthy");
    Ok(())
}

/// Path of the snapshot; built first when only the archive is there.
async fn prepare_timetable(config: &Config) -> Result<PathBuf> {
    let output = config.data_dir.join("timetable.bin");
    // The archive downloaded last, else the one provided at installation.
    let downloaded = config.data_dir.join(live::UPDATE_DIR).join("static.zip");
    let provided = config.static_gtfs.clone();
    let zip = if downloaded.is_file() { downloaded } else { provided };
    let usable = output.clone();
    if tokio::task::spawn_blocking(move || snapshot::load(&usable).is_ok()).await? {
        return Ok(output);
    }
    let zip = if !zip.is_file() && config.feed_mode == FeedMode::Live {
        info!("no archive provided: downloading the first one");
        live::first_archive(config).await?
    } else {
        zip
    };
    ensure!(zip.is_file(), "no timetable: put the GTFS archive in {}", zip.display());
    info!("building the timetable");
    live::build_in_child(&zip, &output).await?;
    Ok(output)
}

async fn serve(config: Config) -> Result<()> {
    std::fs::create_dir_all(&config.data_dir)?;
    let snapshot_path = prepare_timetable(&config).await?;
    let timetable = tokio::task::spawn_blocking(move || snapshot::load(&snapshot_path)).await??;
    let recording = match config.feed_mode {
        FeedMode::Replay => Some(replay::Recording::open(&config.replay_dir)?),
        FeedMode::Live => None,
    };
    let clock = recording.as_ref().map_or(Clock::Real, replay::Recording::clock);
    let push: Box<dyn PushSender> = match config.push_mode {
        PushMode::Log => Box::new(LogSender),
        PushMode::Expo => Box::new(ExpoSender::new(live::client()?, &config)),
    };
    let store =
        SqliteStore::open(&config.data_dir.join("bus.db")).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("cannot listen on {}", config.listen))?;
    info!(
        listen = %config.listen,
        mode = ?config.feed_mode,
        timetable = timetable.version,
        photos = config.photos_enabled,
        "starting"
    );
    let (app, engine) = App::new(config, clock, Arc::new(timetable), Arc::new(store), push)?;

    let feeder = app.clone();
    let mut feed = tokio::spawn(async move {
        match recording {
            Some(recording) => replay::run(feeder, engine, recording).await,
            None => live::run(feeder, engine).await,
        }
    });
    jobs::start(&app);

    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (router, limits) = (api::router(app.clone()), Limits::new(&app.config));
    let mut server =
        tokio::spawn(server::serve(listener, router, limits, async { _ = stopped.await }));
    let outcome = tokio::select! {
        () = shutdown_signal() => Ok(()),
        // Without a feed the map would lie: stop, and let the supervisor restart.
        result = &mut feed => result.map_err(Into::into).and_then(|r| r).and(Err(anyhow::anyhow!("feed stopped"))),
        result = &mut server => result.map_err(Into::into),
    };
    if let Err(error) = &outcome {
        error!(%error, "stopping after a failure");
    }
    info!("stopping");
    let _ = stop.send(());
    if !server.is_finished() {
        // Open sockets never end by themselves.
        let _ = tokio::time::timeout(Duration::from_secs(5), &mut server).await;
    }
    let shared = app.clone();
    app.store(move |store| {
        if !shared.config.is_demo() {
            shared.stats.flush()?;
        }
        shared.punctuality.flush(store)
    })
    .await
    .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    outcome
}

async fn shutdown_signal() {
    let interrupt = async { _ = tokio::signal::ctrl_c().await };
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => _ = signal.recv().await,
            Err(_) => std::future::pending().await,
        }
    };
    tokio::select! { () = interrupt => {}, () = terminate => {} }
}
