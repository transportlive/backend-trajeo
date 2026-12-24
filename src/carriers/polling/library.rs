//! Where the archives and the timetables made from them are kept, and the
//! timetable to start with.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, ensure};
use tracing::{info, warn};

use super::archive::first_archive;
use crate::carriers::Registry;
use crate::core::config::{Config, FeedMode};
use crate::core::time::{Day, format_day, local_day};
use crate::timetable::{Timetable, snapshot};

/// Longest conversion of one archive.
const BUILD_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Clone)]
pub struct Library {
    data: PathBuf,
    provided: PathBuf,
}

impl Library {
    pub fn new(config: &Config) -> Self {
        Self { data: config.data_dir.clone(), provided: config.carriers_dir.clone() }
    }

    /// Timetable of one carrier.
    pub fn part(&self, carrier: &str) -> PathBuf {
        self.data.join("timetables").join(format!("{carrier}.bin"))
    }

    /// All of them together.
    pub fn network(&self) -> PathBuf {
        self.data.join("timetables/network.bin")
    }

    /// Folder of the downloads of a carrier.
    pub fn updates(&self, carrier: &str) -> PathBuf {
        self.data.join("update").join(carrier)
    }

    /// The archive downloaded last, else the one provided at installation.
    fn archive(&self, carrier: &str) -> Option<PathBuf> {
        let downloaded = self.updates(carrier).join("static.zip");
        let provided = self.provided.join(carrier).join("gtfs.zip");
        [downloaded, provided].into_iter().find(|p| p.is_file())
    }

    /// The timetable of a carrier, before it is accepted.
    pub fn candidate(&self, carrier: &str) -> PathBuf {
        self.updates(carrier).join("candidate.bin")
    }

    fn parts(&self, carriers: &Registry) -> Vec<PathBuf> {
        let parts = carriers.iter().map(|c| self.part(c.profile().id));
        parts.filter(|p| p.is_file()).collect()
    }

    /// Joins the timetables of all the carriers. The result takes its place only
    /// once it is complete.
    pub async fn merge(&self, carriers: &Registry, today: Day) -> Result<Timetable> {
        self.merge_parts(self.parts(carriers), self.network(), today).await
    }

    /// Joins the candidate of one carrier with the timetables of the others, to see
    /// whether it may take its place. Gives the ids of the carriers in the result.
    pub async fn try_merge(
        &self,
        carriers: &Registry,
        candidate: &str,
        today: Day,
    ) -> Result<Vec<String>> {
        let parts = carriers.iter().map(|carrier| match carrier.profile().id {
            id if id == candidate => self.candidate(id),
            id => self.part(id),
        });
        let parts = parts.filter(|part| part.is_file()).collect();
        let trial = self.updates(candidate).join("trial.bin");
        let network = self.merge_parts(parts, trial.clone(), today).await;
        let _ = std::fs::remove_file(trial);
        let network = network?;
        Ok(network.parts.iter().map(|part| network.text(part.id).to_owned()).collect())
    }

    async fn merge_parts(
        &self,
        parts: Vec<PathBuf>,
        output: PathBuf,
        today: Day,
    ) -> Result<Timetable> {
        ensure!(
            !parts.is_empty(),
            "no timetable: put a GTFS archive in {}/<carrier>/gtfs.zip",
            self.provided.display()
        );
        let mut arguments = vec![
            "merge-timetables".into(),
            format_day(today).into(),
            output.clone().into_os_string(),
        ];
        arguments.extend(parts.into_iter().map(PathBuf::into_os_string));
        run_child(&arguments).await?;
        load(output).await
    }
}

async fn load(path: PathBuf) -> Result<Timetable> {
    tokio::task::spawn_blocking(move || snapshot::load(&path)).await?
}

/// Runs this program again for a heavy task: its memory goes away with it.
async fn run_child(arguments: &[std::ffi::OsString]) -> Result<()> {
    let status = tokio::process::Command::new(std::env::current_exe()?)
        .args(arguments)
        .kill_on_drop(true)
        .status();
    // Usually some seconds. The child is killed when the wait ends.
    let status =
        tokio::time::timeout(BUILD_TIMEOUT, status).await.context("the child took too long")??;
    ensure!(status.success(), "{} failed: {status}", arguments[0].display());
    Ok(())
}

/// Converts the archive of a carrier.
pub(super) async fn build(carrier: &str, zip: &Path, output: &Path) -> Result<()> {
    run_child(&["build-timetable".into(), carrier.into(), zip.into(), output.into()]).await
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The timetable of a carrier, built when it is missing or older than its
/// archive. Tells whether it is new. `url` = where to find a first archive.
async fn prepare_part(
    library: &Library,
    config: &Config,
    carrier: &str,
    url: Option<&str>,
) -> Result<bool> {
    let output = library.part(carrier);
    let archive = library.archive(carrier);
    let is_newer = |zip: &PathBuf| modified(zip) > modified(&output);
    if !archive.as_ref().is_some_and(is_newer) && load(output.clone()).await.is_ok() {
        return Ok(false);
    }
    let zip = match archive {
        Some(zip) => zip,
        None => {
            let url = url.context("no archive yet")?;
            info!(carrier, "no archive provided: downloading the first one");
            first_archive(config, &library.updates(carrier), url).await?
        }
    };
    info!(carrier, "building the timetable");
    build(carrier, &zip, &output).await?;
    Ok(true)
}

/// The network to start with. A carrier without a usable archive is left out:
/// the others go on. `now` is the time of the service.
pub async fn prepare(config: &Config, carriers: &Registry, now: i64) -> Result<Timetable> {
    let library = Library::new(config);
    std::fs::create_dir_all(library.data.join("timetables"))?;
    let mut is_new = false;
    let mut missing = Vec::new();
    for carrier in carriers.iter() {
        let profile = carrier.profile();
        match prepare_part(&library, config, profile.id, None).await {
            Ok(built) => is_new |= built,
            Err(error) => {
                warn!(carrier = profile.id, %error, "no new timetable for this carrier");
                missing.push(profile);
            }
        }
    }
    // One timetable is enough to start. The poller soon asks for the others: a slow
    // operator must not keep everybody waiting.
    if config.feed_mode == FeedMode::Live && library.parts(carriers).is_empty() {
        for profile in missing {
            let url = Some(profile.archive_path);
            match prepare_part(&library, config, profile.id, url).await {
                Ok(_) => break,
                Err(error) => warn!(carrier = profile.id, %error, "no first timetable"),
            }
        }
    }
    let parts = library.parts(carriers);
    let network = library.network();
    is_new |= parts.iter().any(|part| modified(part) > modified(&network));
    // Earlier versions compressed it: it would then stay in memory.
    is_new |= !snapshot::is_in_place(&network);
    if !is_new && let Ok(known) = load(network).await {
        // The list of carriers may have changed since.
        let ids = carriers.iter().map(|c| c.profile().id);
        let wanted: Vec<&str> = ids.filter(|id| library.part(id).is_file()).collect();
        if known.parts.iter().map(|p| known.text(p.id)).eq(wanted) {
            return Ok(known);
        }
    }
    let error = match library.merge(carriers, local_day(now)).await {
        Ok(network) => return Ok(network),
        Err(error) => error,
    };
    // The merge writes nothing when it fails: the last good network is still there.
    warn!(%error, "timetables not joined, the last network is used");
    load(library.network()).await.map_err(|_| error)
}
