//! Punctuality measured at stops, aggregated at once: no trip is kept.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use serde::Serialize;

use crate::feed::parse::RawTripUpdate;
use crate::gtfs::Timetable;
use crate::stats::day::Measure;
use crate::store::{Punctuality, PunctualityKey, Store};
use crate::time::{
    Day, local_day, local_hour, local_minutes, local_month, month_of, service_origin,
};

/// "On time": less than three minutes late, and not more than one early.
pub const ON_TIME_SECONDS: i32 = 180;
const EARLY_SECONDS: i32 = -60;
/// Cells with fewer passages are not published.
pub const MINIMUM_PASSAGES: i64 = 5;

pub fn is_on_time(delay: i32) -> bool {
    delay > EARLY_SECONDS && delay < ON_TIME_SECONDS
}

pub fn is_early(delay: i32) -> bool {
    delay <= EARLY_SECONDS
}

#[derive(Default)]
struct Inner {
    /// Last stop sequence already counted for each running trip.
    counted: HashMap<(String, Day), u32>,
    pending: HashMap<PunctualityKey, Punctuality>,
    /// The first feed after a start may repeat what was counted before it.
    started: bool,
}

#[derive(Default)]
pub struct PunctualityBook(Mutex<Inner>);

impl PunctualityBook {
    /// Counts the passages that are new since the last call, and returns them
    /// with the cancelled ones for the statistics.
    pub fn observe(
        &self,
        timetable: &Timetable,
        updates: &[RawTripUpdate],
        now: i64,
    ) -> Vec<Measure> {
        self.count(timetable, updates, now, false)
    }

    /// Also counts the first feed. For a replay, which only has one.
    pub fn observe_all(&self, timetable: &Timetable, updates: &[RawTripUpdate], now: i64) {
        self.count(timetable, updates, now, true);
    }

    fn count(
        &self,
        t: &Timetable,
        updates: &[RawTripUpdate],
        now: i64,
        count_first: bool,
    ) -> Vec<Measure> {
        let mut measures = Vec::new();
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let skip = !std::mem::replace(&mut inner.started, true) && !count_first;
        let mut counted = HashMap::with_capacity(updates.len());
        for update in updates {
            let key = (update.trip_id.clone(), update.day);
            let before = inner.counted.get(&key).copied();
            let mut last = before;
            let Some(trip) = t.find_trip(&update.trip_id) else { continue };
            let pattern = t.pattern_of(trip);
            // Each trip counts once for its route: at the first measure from
            // the middle of its way on.
            let middle = pattern.stop_count / 2;
            let mut main_done =
                before.is_some_and(|s| t.position_of_sequence(pattern, s) >= Some(middle));
            let mut measure = |position: u32, delay: Option<i32>| {
                let due = service_origin(update.day) + i64::from(t.departure(trip, position));
                let main = position >= middle && !main_done;
                main_done |= main;
                Measure {
                    stop: t.text(t.stops[t.stop_at(pattern, position) as usize].id).to_owned(),
                    route: t.text(t.routes[pattern.route as usize].id).to_owned(),
                    minute: local_minutes(due),
                    delay,
                    main,
                }
            };
            if update.cancelled {
                // A cancelled passage counts when it should have taken place.
                for position in 0..pattern.stop_count {
                    let sequence =
                        u32::from(t.pattern_sequences[(pattern.first_stop + position) as usize]);
                    let due = service_origin(update.day) + i64::from(t.departure(trip, position));
                    if due > now {
                        break;
                    }
                    if before.is_none_or(|b| sequence > b) {
                        last = Some(sequence);
                        if !skip {
                            measures.push(measure(position, None));
                        }
                    }
                }
                counted.extend(last.map(|last| (key, last)));
                continue;
            }
            for seen in &update.observations {
                if seen.time > now || before.is_some_and(|b| seen.sequence <= b) {
                    continue;
                }
                last = last.max(Some(seen.sequence));
                let Some(position) = t.position_of_sequence(pattern, seen.sequence) else {
                    continue;
                };
                if skip {
                    continue;
                }
                measures.push(measure(position, Some(seen.delay)));
                let scheduled = service_origin(update.day) + i64::from(t.departure(trip, position));
                let cell = PunctualityKey {
                    month: local_month(scheduled),
                    route_id: t.text(t.routes[pattern.route as usize].id).to_owned(),
                    stop_id: t.text(t.stops[t.stop_at(pattern, position) as usize].id).to_owned(),
                    hour: local_hour(scheduled),
                };
                let value = inner.pending.entry(cell).or_default();
                value.passages += 1;
                value.delay_sum += i64::from(seen.delay);
                value.on_time += i64::from(is_on_time(seen.delay));
            }
            if let Some(last) = last {
                counted.insert(key, last);
            }
        }
        // Trips that left the feed are over.
        inner.counted = counted;
        measures
    }

    /// Moves the counters to the database. Blocking.
    pub fn flush(&self, store: &dyn Store) -> crate::store::Result<()> {
        let pending = std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()).pending);
        if pending.is_empty() {
            return Ok(());
        }
        store.add_punctuality(&pending.into_iter().collect::<Vec<_>>())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dataset {
    pub id: String,
    /// Stable name of this kind of dataset, for apps with their own texts.
    pub kind: &'static str,
    pub title: String,
    pub period: String,
    pub format: &'static str,
    pub bytes: u64,
    pub updated_at: i64,
    pub url: String,
    pub license: &'static str,
    pub attribution: String,
    pub method: &'static str,
}

const KIND: &str = "punctuality";
const METHOD: &str = "Données dérivées, non officielles. Passages mesurés par l’opérateur à chaque arrêt, \
regroupés par mois, ligne, arrêt et heure locale. À l’heure : moins de 3 min de retard et moins de 1 min \
d’avance. Les cases de moins de 5 passages sont omises. Les passages pendant une interruption de la \
collecte manquent. Un mois est publié une seule fois, lorsqu’il est terminé.";

/// Writes one CSV file per finished month, once. Versions of a month in
/// progress would give away single passages by difference. Blocking.
pub fn export(store: &dyn Store, dir: &Path, today: Day) -> Result<()> {
    fs::create_dir_all(dir)?;
    // The first of a month still receives passages of the night before.
    let published = |month: &str| month < month_of(today - 1).as_str();
    // Files of older versions, written while their month was in progress.
    for entry in fs::read_dir(dir)?.flatten() {
        let name = entry.file_name();
        let month = name.to_str().and_then(|n| n.strip_prefix("punctuality-")?.get(..7));
        if month.is_some_and(|m| !published(m)) {
            fs::remove_file(entry.path())?;
        }
    }
    let months = store.punctuality_months().map_err(|e| anyhow::anyhow!("{e:?}"))?;
    for month in months.iter().filter(|m| published(m)) {
        let path = dir.join(format!("punctuality-{month}.csv"));
        if is_final(&path, month) {
            continue;
        }
        let temporary = path.with_extension("tmp");
        let mut file = BufWriter::new(File::create(&temporary)?);
        writeln!(file, "month,route_id,stop_id,hour,passages,mean_delay_seconds,on_time_share")?;
        store
            .export_punctuality(month, MINIMUM_PASSAGES, &mut file)
            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
        file.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        fs::rename(temporary, path)?;
    }
    Ok(())
}

/// Written after the end of its month.
fn is_final(path: &Path, month: &str) -> bool {
    let written = fs::metadata(path).and_then(|m| m.modified());
    written.is_ok_and(|t| month_of(local_day(crate::clock::unix(t)) - 1).as_str() > month)
}

/// Path of a published dataset. Only names produced by `export` are accepted.
pub fn dataset_path(dir: &Path, id: &str) -> Option<PathBuf> {
    let month = id.strip_prefix("punctuality-")?;
    let valid = month.len() == 7 && month.bytes().all(|b| b.is_ascii_digit() || b == b'-');
    valid.then(|| dir.join(format!("{id}.csv"))).filter(|p| p.is_file())
}

/// `2026-12` is written `décembre 2026`.
fn french_month(month: &str) -> String {
    const NAMES: [&str; 12] = [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ];
    let parts = month.split_once('-').and_then(|(year, number)| {
        let index = number.parse::<usize>().ok()?.checked_sub(1)?;
        Some(format!("{} {year}", NAMES.get(index)?))
    });
    parts.unwrap_or_else(|| month.to_owned())
}

pub fn datasets(dir: &Path, attribution: &str) -> Vec<Dataset> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<Dataset> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.strip_suffix(".csv")?.to_owned();
            let month = name.strip_prefix("punctuality-")?.to_owned();
            let metadata = entry.metadata().ok()?;
            Some(Dataset {
                kind: KIND,
                title: format!("Ponctualité par ligne, arrêt et heure, {}", french_month(&month)),
                period: month,
                format: "csv",
                bytes: metadata.len(),
                updated_at: metadata.modified().map_or(0, crate::clock::unix),
                url: format!("/v1/open/datasets/{name}.csv"),
                license: "CC BY 4.0",
                attribution: attribution.to_owned(),
                method: METHOD,
                id: name,
            })
        })
        .collect();
    found.sort_by(|a, b| b.id.cmp(&a.id));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::parse::Observation;
    use crate::testing::{DAY, line_timetable};

    fn update(until: u32) -> Vec<RawTripUpdate> {
        let time = service_origin(DAY) + 8 * 3600;
        vec![RawTripUpdate {
            trip_id: "1-A".into(),
            day: DAY,
            cancelled: false,
            observations: (1..=until)
                .map(|sequence| Observation { sequence, delay: 60 * sequence as i32, time })
                .collect(),
            skipped: vec![],
        }]
    }

    fn passages(book: &PunctualityBook) -> i64 {
        book.0.lock().unwrap().pending.values().map(|p| p.passages).sum()
    }

    #[test]
    fn each_passage_is_counted_once() {
        let t = line_timetable();
        let book = PunctualityBook::default();
        let now = service_origin(DAY) + 9 * 3600;
        book.observe(&t, &update(1), now);
        assert_eq!(passages(&book), 0, "may have been counted before the restart");
        book.observe(&t, &update(3), now);
        book.observe(&t, &update(3), now);
        assert_eq!(passages(&book), 2);
        let inner = book.0.lock().unwrap();
        let on_time: i64 = inner.pending.values().map(|p| p.on_time).sum();
        assert_eq!(on_time, 1, "2 min late is on time, 3 min is not");
        assert!(inner.pending.keys().all(|k| k.hour == 8 && k.month == "2026-12"));
    }

    #[test]
    fn statistics_get_each_passage_and_one_main_measure_per_trip() {
        let t = line_timetable();
        let book = PunctualityBook::default();
        let at = |minutes: i64| service_origin(DAY) + 8 * 3_600 + minutes * 60;
        let mut updates = update(1);
        // 2-A runs from 08:30 to 08:36, and is cancelled.
        updates.push(RawTripUpdate {
            trip_id: "2-A".into(),
            day: DAY,
            cancelled: true,
            observations: vec![],
            skipped: vec![],
        });
        assert!(book.observe(&t, &updates, at(29)).is_empty());
        let mut seen = Vec::new();
        for (until, minute) in [(2, 30), (4, 33), (4, 35), (4, 50)] {
            updates[0] = update(until).remove(0);
            seen.extend(book.observe(&t, &updates, at(minute)));
        }
        let list = |cancelled: bool| -> Vec<(&str, u16, bool)> {
            let kept = seen.iter().filter(|m| m.delay.is_none() == cancelled);
            kept.map(|m| (m.stop.as_str(), m.minute, m.main)).collect()
        };
        assert_eq!(list(false), [("B", 482, false), ("C", 484, true), ("D", 486, false)]);
        let gone = [("A", 510, false), ("B", 512, false), ("C", 514, true), ("D", 516, false)];
        assert_eq!(list(true), gone);
        assert!(seen.iter().all(|m| m.route == "R1"));
    }

    #[test]
    fn future_times_are_predictions_not_measures() {
        let book = PunctualityBook::default();
        book.observe_all(&line_timetable(), &update(3), service_origin(DAY));
        assert_eq!(passages(&book), 0);
    }

    #[test]
    fn a_month_is_published_once_and_only_when_finished() {
        let dir = tempfile::tempdir().unwrap();
        let db = tempfile::tempdir().unwrap();
        let store = crate::store::sqlite::SqliteStore::open(&db.path().join("t.db")).unwrap();
        let add = || {
            let key = PunctualityKey {
                month: "2026-01".into(),
                route_id: "R1".into(),
                stop_id: "B".into(),
                hour: 8,
            };
            let value = Punctuality { passages: 9, delay_sum: 90, on_time: 9 };
            store.add_punctuality(&[(key, value)]).unwrap();
        };
        let day = |text| crate::time::parse_iso_date(text).unwrap();
        let path = dir.path().join("punctuality-2026-01.csv");
        add();
        // A file of the month in progress, from an older version, goes away.
        fs::write(&path, "partial").unwrap();
        export(&store, dir.path(), day("2026-01-31")).unwrap();
        assert!(!path.exists());
        export(&store, dir.path(), day("2026-02-01")).unwrap();
        assert!(!path.exists(), "the last night may still arrive");
        export(&store, dir.path(), day("2026-02-02")).unwrap();
        let first = fs::read_to_string(&path).unwrap();
        assert!(first.contains("R1,B,8,9,10"));
        add();
        export(&store, dir.path(), day("2026-02-03")).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), first, "no second version");
        let listed = datasets(dir.path(), "source");
        assert_eq!(listed[0].title, "Ponctualité par ligne, arrêt et heure, janvier 2026");
        assert_eq!(listed[0].kind, "punctuality");
    }

    #[test]
    fn dataset_names_cannot_leave_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("punctuality-2026-12.csv"), "x").unwrap();
        assert!(dataset_path(dir.path(), "punctuality-2026-12").is_some());
        for bad in ["../punctuality-2026-12", "punctuality-../../x", "punctuality-2026-11", "users"]
        {
            assert!(dataset_path(dir.path(), bad).is_none(), "{bad}");
        }
    }
}
