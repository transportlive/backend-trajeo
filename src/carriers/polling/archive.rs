//! The timetable archives: downloaded when they change, converted, checked, put
//! in service together.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use reqwest::StatusCode;
use reqwest::header::ETAG;
use tokio::io::AsyncWriteExt;
use tracing::{info, warn};

use super::Shared;
use super::library::{Library, build};
use super::upstream::{Upstream, client, header};
use crate::carriers::model::Profile;
use crate::core::clock::real_now;
use crate::core::files::free_bytes;
use crate::core::time::{Day, local_day};
use crate::timetable::{Timetable, snapshot};

/// An archive that could not be used is not downloaded again before this.
pub(super) const REJECTED_SECONDS: i64 = 86_400;

const MAX_STATIC_BYTES: u64 = 400 * 1024 * 1024;
/// A whole archive must arrive within this many seconds, however slowly it drips:
/// the carriers are served one after the other.
const DOWNLOAD_TIMEOUT: u32 = 900;
/// Must stay free besides the archive: its conversion writes files too, and the
/// database must always find room.
const MARGIN_BYTES: u64 = 512 << 20;

/// Refuses a new timetable that lost a large part of the network of its carrier.
/// `old` holds all the carriers in service.
pub(super) fn check_replacement(old: &Timetable, new: &Timetable, today: Day) -> Result<()> {
    ensure!(new.last_day >= today, "the new timetable is already over");
    ensure!(new.base_day <= today, "the new timetable has not begun");
    let carrier = new.parts.first().map_or("", |part| new.text(part.id));
    let Some(at) = old.parts.iter().position(|p| old.text(p.id) == carrier) else {
        return Ok(());
    };
    let part = &old.parts[at];
    let stops = old.stops.iter().filter(|s| usize::from(s.part) == at).count();
    ensure!(new.routes.len() * 2 >= part.route_count as usize, "half of the routes are gone");
    ensure!(new.stops.len() * 2 >= stops, "half of the stops are gone");
    ensure!(new.trips.len() * 4 >= part.trip_count as usize, "most trips are gone");
    Ok(())
}

/// One carrier after the other, so that the memory of the builds does not add up,
/// then a single change of timetable for the sockets.
pub(super) async fn watch_static(shared: Arc<Shared>) {
    let mut is_new = false;
    loop {
        for carrier in shared.app.carriers.iter() {
            let profile = carrier.profile();
            if !shared.budget.take_archive(shared.clock.now()) {
                continue;
            }
            match update_static(&shared, profile).await {
                Ok(changed) => {
                    is_new |= changed;
                    // Its riders have nothing yet: they do not wait for the others.
                    let is_first = changed && !is_in_service(&shared, profile.id);
                    if is_first && put_in_service(&shared).await.is_ok() {
                        info!(carrier = profile.id, "first timetable in service");
                        is_new = false;
                    }
                }
                Err(error) => {
                    let carrier = profile.id;
                    warn!(carrier, %error, "timetable not updated, the current one stays");
                }
            }
        }
        if is_new {
            match put_in_service(&shared).await {
                Ok(()) => {
                    info!("new timetable in service");
                    is_new = false;
                }
                Err(error) => warn!(%error, "timetables not joined, the current one stays"),
            }
        }
        tokio::time::sleep(Duration::from_secs_f64(shared.budget.archive_period())).await;
    }
}

fn is_in_service(shared: &Shared, carrier: &str) -> bool {
    let t = &shared.app.state().timetable;
    t.parts.iter().any(|part| t.text(part.id) == carrier)
}

/// Downloads the archive unless it is one of `known`. Returns the file and its
/// ETag.
async fn download(
    upstream: &Upstream,
    url: &str,
    known: &str,
    dir: &Path,
    second: Duration,
) -> Result<Option<(PathBuf, Option<String>)>> {
    let work = receive(upstream, url, known, dir);
    tokio::time::timeout(second * DOWNLOAD_TIMEOUT, work).await.context("archive too slow")?
}

async fn receive(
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
    let expected = response.content_length().unwrap_or(MAX_STATIC_BYTES);
    ensure!(expected <= MAX_STATIC_BYTES, "archive too large");
    let folder = dir.to_owned();
    let free = tokio::task::spawn_blocking(move || free_bytes(&folder)).await??;
    ensure!(free >= expected + MARGIN_BYTES, "the data disk is almost full");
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
pub(super) async fn first_archive(
    config: &crate::core::config::Config,
    dir: &Path,
    path: &str,
) -> Result<PathBuf> {
    let upstream = Upstream { client: client()?, key: config.partner_key.0.clone() };
    tokio::fs::create_dir_all(dir).await?;
    let url = format!("{}/{path}", config.upstream_url.trim_end_matches('/'));
    let (path, _) = download(&upstream, &url, "", dir, Duration::from_secs(1))
        .await?
        .context("no archive received")?;
    let archive = dir.join("static.zip");
    tokio::fs::rename(path, &archive).await?;
    Ok(archive)
}

/// ETag of an archive that could not be used, if that was recent.
pub(super) fn rejected_etag(note: &str, now: i64) -> Option<&str> {
    let (time, etag) = note.split_once('\n')?;
    (0..REJECTED_SECONDS).contains(&(now - time.parse::<i64>().ok()?)).then_some(etag)
}

/// Tells whether the timetable of the carrier changed on the disk.
async fn update_static(shared: &Shared, profile: &Profile) -> Result<bool> {
    let library = Library::new(&shared.app.config);
    let dir = library.updates(profile.id);
    tokio::fs::create_dir_all(&dir).await?;
    let (etag_file, rejected_file) = (dir.join("static.etag"), dir.join("static.rejected"));
    let current = tokio::fs::read_to_string(&etag_file).await.ok();
    let note = tokio::fs::read_to_string(&rejected_file).await.unwrap_or_default();
    // The archive in service, and the one that was refused lately.
    let known: Vec<&str> =
        current.as_deref().into_iter().chain(rejected_etag(&note, real_now())).collect();
    let url = shared.url(profile.archive_path);
    let known_too = known.join(", ");
    let found = download(&shared.upstream, &url, &known_too, &dir, shared.second).await?;
    let Some((archive, etag)) = found else { return Ok(false) };
    // Without conditional requests the server may send again what was refused.
    if etag.as_deref().is_some_and(|etag| known.contains(&etag)) {
        return Ok(false);
    }
    if let Err(error) = install(shared, profile.id, &dir, &archive).await {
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

/// Converts an archive, checks it and puts it in the place of the old one.
async fn install(shared: &Shared, carrier: &str, dir: &Path, archive: &Path) -> Result<()> {
    let library = Library::new(&shared.app.config);
    let candidate = library.candidate(carrier);
    build(carrier, archive, &candidate).await?;
    let today = local_day(shared.app.clock.now());
    // The whole network with it, before it replaces anything: at the next start
    // there would be no way back.
    let joined = library.try_merge(&shared.app.carriers, carrier, today).await?;
    let is_kept = |id: &str| joined.iter().any(|known| known == id);
    ensure!(is_kept(carrier), "refused by the merge");
    let state = shared.app.state();
    let t = &state.timetable;
    ensure!(t.parts.iter().all(|part| is_kept(t.text(part.id))), "leaves no room for another");
    let current = library.part(carrier);
    let (archive, stored) = (archive.to_owned(), dir.join("static.zip"));
    let app = shared.app.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        check_replacement(&app.state().timetable, &snapshot::load(&candidate)?, today)?;
        if let Some(folder) = current.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // The archive first: at the next start a timetable older than its archive
        // is built again.
        std::fs::rename(archive, stored)?;
        // Keep the previous version, to go back by hand if needed.
        let _ = std::fs::rename(&current, current.with_extension("previous"));
        std::fs::rename(&candidate, &current).context("cannot replace the snapshot")
    })
    .await?
}

async fn put_in_service(shared: &Arc<Shared>) -> Result<()> {
    let today = local_day(shared.app.clock.now());
    let network = Library::new(&shared.app.config).merge(&shared.app.carriers, today).await?;
    let shared = shared.clone();
    tokio::task::spawn_blocking(move || {
        let mut engine = shared.engine();
        engine.set_timetable(Arc::new(network));
        shared.app.publish(engine.refresh(shared.app.clock.now()));
    })
    .await?;
    Ok(())
}
