//! Loops over recorded samples of all the carriers. The service clock follows the
//! recording, so departures, estimates and itineraries agree with the map.
//!
//! `recording-log.txt` tells when each sample was received: one line for each
//! request, `<unix time> <path> <status> <bytes>`. The answers of a path are
//! numbered in the same order.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use tracing::{info, warn};

use super::model::{Context, FeedKind, FeedSpec, Realtime};
use super::{Carrier, Decoder, Registry};
use crate::app::App;
use crate::core::clock::Clock;
use crate::modules::vehicles::engine::Engine;
use crate::timetable::Timetable;
use crate::timetable::days::DayCache;

/// The samples of one feed, in order, each with the time of its reception.
struct Track {
    carrier: &'static dyn Carrier,
    kind: FeedKind,
    samples: Vec<(i64, PathBuf)>,
}

impl Track {
    /// The sample in force. The first one also stands for what came before it:
    /// some feeds were only read once.
    fn at(&self, now: i64) -> usize {
        self.samples.partition_point(|(time, _)| *time <= now).saturating_sub(1)
    }
}

pub struct Recording {
    tracks: Vec<Track>,
    first: i64,
    last: i64,
}

/// Pause between the last sample and the first one of the next loop.
const LOOP_GAP: i64 = 15;
/// Longest time between two states: the estimated vehicles move without samples.
const PUBLISH_PERIOD: i64 = 18;

/// Times of the good answers for a path.
fn received(log: &str, path: &str) -> Vec<i64> {
    let lines = log.lines().map(|line| line.split(' ').collect::<Vec<_>>());
    lines
        .filter(|line| line.len() == 4 && line[1] == path && line[2] == "200")
        .filter_map(|line| line[0].parse().ok())
        .collect()
}

/// A feed that carries its date can do without the log.
fn own_time(carrier: &dyn Carrier, spec: &FeedSpec, path: &Path) -> Result<i64> {
    ensure!(spec.dated, "not in the recording log");
    let (timetable, days) = (Timetable::default(), DayCache::default());
    let context = Context { timetable: &timetable, days: &days, now: 0 };
    let feed = carrier.decoder().decode(spec.kind, &std::fs::read(path)?, &context)?;
    Ok(feed.feed_time())
}

fn samples(
    carrier: &dyn Carrier,
    spec: &FeedSpec,
    dir: &Path,
    log: &str,
) -> Result<Vec<(i64, PathBuf)>> {
    let times = received(log, spec.path);
    let mut found = Vec::new();
    for number in 0..100 {
        let path = dir.join(format!("{}-{number:02}.json", spec.samples));
        if !path.is_file() {
            continue;
        }
        let time = match times.get(number) {
            Some(time) => *time,
            None => own_time(carrier, spec, &path)
                .with_context(|| format!("no time for {}", path.display()))?,
        };
        found.push((time, path));
    }
    found.sort();
    found.dedup_by_key(|(time, _)| *time);
    Ok(found)
}

impl Recording {
    /// Reads the recordings under `<dir>/<carrier>/replay`. A carrier without one
    /// only has its timetable.
    pub fn open(dir: &Path, carriers: &Registry) -> Result<Self> {
        let log = std::fs::read_to_string(dir.join("recording-log.txt")).unwrap_or_default();
        let mut tracks = Vec::new();
        for carrier in carriers.iter() {
            let folder = dir.join(carrier.profile().id).join("replay");
            for spec in carrier.feeds() {
                let samples = samples(carrier, spec, &folder, &log)?;
                if !samples.is_empty() {
                    tracks.push(Track { carrier, kind: spec.kind, samples });
                }
            }
        }
        // The positions give the rhythm when there are some.
        let times = |only_positions: bool| {
            let wanted = |t: &&Track| !only_positions || t.kind == FeedKind::Positions;
            let times = tracks.iter().filter(wanted).flat_map(|t| &t.samples).map(|(t, _)| *t);
            Some((times.clone().min()?, times.max()?))
        };
        let (first, last) = times(true)
            .or_else(|| times(false))
            .with_context(|| format!("no recording in {}/<carrier>/replay", dir.display()))?;
        Ok(Self { tracks, first, last })
    }

    pub fn clock(&self) -> Clock {
        Clock::looping(self.first, self.last - self.first + LOOP_GAP)
    }
}

/// Where the replay is.
struct Player {
    recording: Recording,
    engine: Engine,
    decoders: Vec<(&'static str, Box<dyn Decoder>)>,
    /// Sample shown for each track.
    shown: Vec<Option<usize>>,
    published: i64,
    is_first: bool,
}

fn decoders(carriers: &Registry) -> Vec<(&'static str, Box<dyn Decoder>)> {
    carriers.iter().map(|c| (c.profile().id, c.decoder())).collect()
}

impl Player {
    fn new(recording: Recording, engine: Engine, carriers: &Registry) -> Self {
        Self {
            shown: vec![None; recording.tracks.len()],
            recording,
            engine,
            decoders: decoders(carriers),
            published: 0,
            is_first: true,
        }
    }

    /// Reads a sample and gives it to the engine.
    fn show(&mut self, app: &App, track: usize, sample: usize) -> Result<()> {
        let track = &self.recording.tracks[track];
        let (time, path) = &track.samples[sample];
        let profile = track.carrier.profile();
        let decoder = self.decoders.iter_mut().find(|(id, _)| *id == profile.id);
        let (_, decoder) = decoder.context("no decoder")?;
        let (timetable, days) = (self.engine.timetable.clone(), self.engine.days());
        let context = Context { timetable: &timetable, days: &days, now: *time };
        let feed = decoder.decode(track.kind, &std::fs::read(path)?, &context)?;
        if let Realtime::TripUpdates(updates) = &feed
            && profile.capabilities.delays
            && self.is_first
        {
            let now = app.clock.now();
            app.punctuality.observe_all(profile.id, &timetable, &updates.items, now);
        }
        self.engine.apply(profile.id, feed);
        Ok(())
    }

    /// Shows what changed since the last call. Blocking.
    fn step(&mut self, app: &App) {
        let now = app.clock.now();
        if now < self.published {
            // The loop starts again: nothing may be remembered of its end.
            self.decoders = decoders(&app.carriers);
            self.shown.fill(None);
            self.published = 0;
        }
        let mut is_new = false;
        for track in 0..self.recording.tracks.len() {
            let sample = self.recording.tracks[track].at(now);
            if self.shown[track] == Some(sample) {
                continue;
            }
            self.shown[track] = Some(sample);
            is_new = true;
            if let Err(error) = self.show(app, track, sample) {
                let Track { carrier, kind, .. } = &self.recording.tracks[track];
                let carrier = carrier.profile().id;
                warn!(carrier, feed = ?kind, %error, "sample not understood");
            }
        }
        self.is_first = false;
        if is_new || now - self.published >= PUBLISH_PERIOD {
            app.publish(self.engine.refresh(now));
            self.published = now;
        }
    }
}

pub async fn run(app: Arc<App>, engine: Engine, recording: Recording) -> Result<()> {
    info!(feeds = recording.tracks.len(), "replaying recorded feeds");
    let mut player = Player::new(recording, engine, &app.carriers);
    loop {
        let shared = app.clone();
        player = tokio::task::spawn_blocking(move || {
            player.step(&shared);
            player
        })
        .await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
