use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use bus_backend::app::App;
use bus_backend::carriers::{Registry, merge, polling, replay};
use bus_backend::core::clock::{Clock, real_now};
use bus_backend::core::config::{Config, FeedMode, PushMode};
use bus_backend::core::database::Database;
use bus_backend::core::server::{self, Limits};
use bus_backend::core::text::{masked_email, shown_line};
use bus_backend::core::time::{local_day, parse_iso_date};
use bus_backend::modules::accounts::model::{Act, Acted, Kind, OPERATOR};
use bus_backend::modules::notifications::push::{AllSenders, ExpoSender, LogSender, PushSender};
use bus_backend::modules::notifications::web::sender::WebSender;
use bus_backend::modules::notifications::web::vapid::new_key;
use bus_backend::modules::{addresses, admin, api_tokens, contributions};
use bus_backend::timetable::{build, rails, snapshot};
use bus_backend::{jobs, router};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

const USAGE: &str = "usage:
  bus-backend [serve]
  bus-backend build-timetable <carrier> <gtfs.zip> <timetable.bin>
  bus-backend merge-timetables <YYYY-MM-DD> <network.bin> <timetable.bin>...
  bus-backend build-addresses <openaddress-bewal.zip> <addresses.idx>
  bus-backend build-tracks <geosporen.geojson> <railway-tracks.bin>
  bus-backend set-moderator <account-id> [--revoke] [--confirm]
  bus-backend set-admin <account-id> [--revoke] [--confirm]
  bus-backend new-web-push-key
  bus-backend contributions list|export [new|answered|accepted|refused]
  bus-backend contributions delete <id>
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
        ["build-timetable", carrier, zip, output] => {
            build_timetable(carrier, Path::new(zip), Path::new(output))
        }
        ["merge-timetables", day, output, ref parts @ ..] if !parts.is_empty() => {
            let parts: Vec<&Path> = parts.iter().map(Path::new).collect();
            merge_timetables(day, &parts, Path::new(output))
        }
        ["build-addresses", zip, output] => build_addresses(Path::new(zip), Path::new(output)),
        ["build-tracks", export, output] => build_tracks(Path::new(export), Path::new(output)),
        ["set-moderator", id, ref options @ ..]
            if options.iter().all(|o| ["--revoke", "--confirm"].contains(o)) =>
        {
            set_moderator(id, !options.contains(&"--revoke"), options.contains(&"--confirm"))
        }
        ["set-admin", id, ref options @ ..]
            if options.iter().all(|o| ["--revoke", "--confirm"].contains(o)) =>
        {
            set_admin(id, !options.contains(&"--revoke"), options.contains(&"--confirm"))
        }
        // Printed for the owner, who puts it in the settings. Written nowhere.
        ["new-web-push-key"] => {
            println!("WEB_PUSH_PRIVATE_KEY={}", new_key()?);
            Ok(())
        }
        ["contributions", ref order @ ..] => {
            let store = Database::open(&Config::from_env()?.data_dir.join("bus.db"))?;
            contributions::command::run(&store, order, &mut std::io::stdout().lock())
        }
        ["healthcheck"] => healthcheck(),
        _ => bail!("{USAGE}"),
    }
}

/// Shares the memory limit of the server: if it runs out, this process goes.
fn give_way() {
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
}

fn build_timetable(carrier: &str, zip: &Path, output: &Path) -> Result<()> {
    give_way();
    let started = Instant::now();
    let import = Registry::enabled(&[])?.get(carrier).context("unknown carrier")?.import();
    let folder = output.parent().filter(|p| !p.as_os_str().is_empty());
    let (mut timetable, report) =
        build::build(&mut build::ZipSource::new(zip)?, &import, folder.or(Some(Path::new("."))))?;
    snapshot::save(&mut timetable, output)?;
    info!(
        carrier,
        ms = started.elapsed().as_millis() as u64,
        version = timetable.version,
        trips = report.trips,
        skipped_trips = report.skipped_trips,
        "timetable built"
    );
    Ok(())
}

/// `day`: the network covers some months around it.
fn merge_timetables(day: &str, parts: &[&Path], output: &Path) -> Result<()> {
    give_way();
    let started = Instant::now();
    let day = parse_iso_date(day).context("the day must be like 2027-01-31")?;
    let network = merge::merge_files(parts, output, day)?;
    info!(
        ms = started.elapsed().as_millis() as u64,
        version = network.version,
        carriers = network.parts.len(),
        trips = network.trips.len(),
        "timetables joined"
    );
    Ok(())
}

/// Makes the copy of the railway tracks that travels with the program, from the
/// export of Infrabel.
fn build_tracks(export: &Path, output: &Path) -> Result<()> {
    let tracks = rails::from_geojson(&std::fs::read(export)?)?;
    let packed = rails::pack(&tracks)?;
    std::fs::write(output, &packed)?;
    info!(tracks = tracks.len(), bytes = packed.len(), "railway tracks built");
    Ok(())
}

/// Builds next to the target, then takes its place: a server that reads the old
/// file finishes with it and opens the new one.
fn build_addresses(zip: &Path, output: &Path) -> Result<()> {
    give_way();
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

/// Addresses are not verified, so anyone could have registered the one of a future
/// moderator or admin: the account id, shown in the app to its owner, is required,
/// and the account is displayed before anything changes. `None`: not confirmed.
fn chosen_account(id: &str, confirmed: bool) -> Result<Option<Database>> {
    ensure!(!id.contains('@'), "give the account id (GET /v1/me), not an email address");
    let config = Config::from_env()?;
    let store = Database::open(&config.data_dir.join("bus.db"))?;
    let user = store.user(id)?;
    let user = user.context("no account with this id")?;
    let created = bus_backend::core::time::format_day(local_day(user.created_at));
    let (name, email) = (shown_line(&user.display_name), masked_email(&user.email));
    println!("{name} | {email} | {} | created {created}", user.kind.as_str());
    if !confirmed {
        println!("Nothing changed. Check with this person, then run again with --confirm.");
        return Ok(None);
    }
    Ok(Some(store))
}

/// The only way to an admin: there is no default account, and an admin cannot make
/// another one from the app.
fn set_admin(id: &str, is_admin: bool, confirmed: bool) -> Result<()> {
    let Some(store) = chosen_account(id, confirmed)? else { return Ok(()) };
    let is_one = store.user(id)?.is_some_and(|user| user.kind == Kind::Admin);
    ensure!(is_admin || is_one, "this account is not an admin: nothing changed");
    let act = Act { at: real_now(), admin: OPERATOR.to_owned(), reason: String::new() };
    match store.set_kind(id, if is_admin { Kind::Admin } else { Kind::User }, &act)? {
        Acted::Done => warn!(account = id, is_admin, "admin changed"),
        Acted::Same => println!("It was already so."),
        Acted::Unknown => bail!("no account with this id"),
        Acted::LastAdmin => bail!("the last admin stays: name another one first"),
        Acted::OtherAdmin | Acted::NotAdmin => bail!("refused"),
    }
    Ok(())
}

fn set_moderator(id: &str, moderator: bool, confirmed: bool) -> Result<()> {
    let Some(store) = chosen_account(id, confirmed)? else { return Ok(()) };
    store.set_moderator(id, moderator)?;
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

async fn serve(config: Config) -> Result<()> {
    std::fs::create_dir_all(&config.data_dir)?;
    let carriers = Registry::enabled(&config.carriers)?;
    let recording = match config.feed_mode {
        FeedMode::Replay => Some(replay::Recording::open(&config.carriers_dir, &carriers)?),
        FeedMode::Live => None,
    };
    let clock = recording.as_ref().map_or(Clock::Real, replay::Recording::clock);
    let timetable = polling::prepare(&config, &carriers, clock.now()).await?;
    let phones: Box<dyn PushSender> = match config.push_mode {
        PushMode::Log => Box::new(LogSender),
        PushMode::Expo => Box::new(ExpoSender::new(polling::client()?, &config)),
    };
    let (key, contact) = (&config.web_push_key.0, &config.web_push_contact);
    let browsers =
        (!key.is_empty()).then(|| WebSender::new(polling::client()?, key, contact)).transpose()?;
    let push = Box::new(AllSenders { phones, browsers });
    let store = Database::open(&config.data_dir.join("bus.db"))?;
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
            None => polling::run(feeder, engine).await,
        }
    });
    let mut tasks = jobs::start(&app);

    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (router, limits) = (router::router(app.clone()), Limits::new(&app.config));
    let mut server =
        tokio::spawn(server::serve(listener, router, limits, async { _ = stopped.await }));
    let outcome = tokio::select! {
        () = shutdown_signal() => Ok(()),
        // Without a feed the map would lie: stop, and let the supervisor restart.
        result = &mut feed => result.map_err(Into::into).and_then(|r| r).and(Err(anyhow::anyhow!("feed stopped"))),
        result = &mut server => result.map_err(Into::into),
        // Without them, nothing is purged and nobody is notified any more.
        result = tasks.join_next() => {
            result.unwrap_or(Ok(())).map_err(Into::into).and(Err(anyhow::anyhow!("a periodic task stopped")))
        }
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
    save_all(&app).await;
    outcome
}

/// What was counted since the last maintenance.
async fn save_all(app: &Arc<App>) {
    if let Err(error) = jobs::save_network_statistics(app).await {
        error!(error = %format_args!("{error:#}"), "statistics of the network not saved");
    }
    let shared = app.clone();
    let saved = app.store(move |store| {
        let counted = if shared.config.is_demo() { Ok(()) } else { shared.stats.flush() };
        if let Err(error) = shared.traffic.save() {
            error!(error = %format_args!("{error:#}"), "usual speeds of the road not saved");
        }
        if let Err(error) = shared.detours.flush(shared.clock.now(), true) {
            error!(%error, "habits of the lines not saved");
        }
        // Each is saved, whatever happens to the others.
        let used = api_tokens::service::settle(&shared, store, true);
        let totals = admin::service::settle(&shared, store);
        shared.punctuality.flush(store).and(used).and(totals).and(Ok(counted?))
    });
    if let Err(error) = saved.await {
        error!(error = %format_args!("{error:#}"), "statistics not saved");
    }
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
