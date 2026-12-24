//! Loops over recorded samples. The service clock follows the recording, so
//! departures, estimates and itineraries agree with the buses on the map.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use tracing::info;

use super::parse;
use crate::app::App;
use crate::clock::Clock;
use crate::live::engine::Engine;

pub struct Recording {
    /// Feed time and file of each positions sample, in order.
    samples: Vec<(i64, PathBuf)>,
    trip_updates: Option<PathBuf>,
    alerts: Option<PathBuf>,
}

/// Pause between the last sample and the first one of the next loop.
const LOOP_GAP: i64 = 15;

impl Recording {
    pub fn open(dir: &Path) -> Result<Self> {
        let mut recording = Self { samples: Vec::new(), trip_updates: None, alerts: None };
        let entries =
            std::fs::read_dir(dir).with_context(|| format!("no recording in {}", dir.display()))?;
        for path in entries.flatten().map(|e| e.path()) {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if !name.ends_with(".json") {
                continue;
            }
            if name.starts_with("vehicles-") {
                let feed = parse::vehicles(&std::fs::read(&path)?)
                    .with_context(|| format!("cannot read {name}"))?;
                recording.samples.push((feed.feed_time, path));
            } else if name.starts_with("trip-updates-") {
                recording.trip_updates = Some(path);
            } else if name.starts_with("alerts-") {
                recording.alerts = Some(path);
            }
        }
        recording.samples.sort();
        recording.samples.dedup_by_key(|s| s.0);
        ensure!(!recording.samples.is_empty(), "no vehicles-*.json in {}", dir.display());
        Ok(recording)
    }

    pub fn clock(&self) -> Clock {
        let first = self.samples[0].0;
        let last = self.samples[self.samples.len() - 1].0;
        Clock::looping(first, last - first + LOOP_GAP)
    }
}

pub async fn run(app: Arc<App>, mut engine: Engine, recording: Recording) -> Result<()> {
    info!(samples = recording.samples.len(), "replaying recorded feeds");
    if let Some(path) = &recording.trip_updates {
        let feed = parse::trip_updates(&std::fs::read(path)?)?;
        app.punctuality.observe_all(&engine.timetable, &feed.items, app.clock.now());
        engine.set_updates(feed.items);
    }
    if let Some(path) = &recording.alerts {
        let feed = parse::alerts(&std::fs::read(path)?)?;
        engine.set_alerts(feed.feed_time, feed.items);
    }
    let mut shown = None;
    loop {
        let now = app.clock.now();
        let current = recording.samples.partition_point(|(time, _)| *time <= now).saturating_sub(1);
        if shown != Some(current) {
            shown = Some(current);
            let path = recording.samples[current].1.clone();
            let app = app.clone();
            engine = tokio::task::spawn_blocking(move || -> Result<Engine> {
                let feed = parse::vehicles(&std::fs::read(path)?)?;
                engine.set_vehicles(feed.feed_time, feed.items);
                app.publish(engine.refresh(app.clock.now()));
                Ok(engine)
            })
            .await??;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
