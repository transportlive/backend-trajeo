//! Files of the public datasets.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use super::response::Dataset;
use crate::core::database::Database;
use crate::core::figures::MINIMUM;
use crate::core::files::{remove, write_atomic_with};
use crate::core::time::{Day, local_day, month_of};

const COLUMNS: &str = "month,route_id,stop_id,hour,passages,mean_delay_seconds,on_time_share";
/// Kept compressed, as it is sent.
const SUFFIX: &str = ".csv.gz";
const KIND: &str = "punctuality";
const METHOD: &str = "Données dérivées, non officielles. Passages mesurés par l’opérateur à chaque arrêt, \
regroupés par mois, ligne, arrêt et heure locale. À l’heure : moins de 3 min de retard et moins de 1 min \
d’avance. Les passages sont arrondis à 5 près, et les cases de moins de 5 passages sont omises. Les passages pendant une interruption de la \
collecte manquent. Un mois est publié une seule fois, lorsqu’il est terminé.";

/// Writes one CSV file per finished month, once, then forgets its counters. Versions of a month in
/// progress would give away single passages by difference. Blocking.
pub fn export(store: &Database, dir: &Path, today: Day) -> Result<()> {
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
    let months = store.punctuality_months()?;
    for month in months.iter().filter(|m| published(m)) {
        let path = dir.join(format!("punctuality-{month}{SUFFIX}"));
        if !is_final(&path, month) {
            publish(store, month, &path).with_context(|| format!("month {month}"))?;
        }
        // The file is what remains, also of the counters that come after it.
        store.delete_punctuality(month)?;
        // Not compressed by older versions.
        remove(&dir.join(format!("punctuality-{month}.csv")))?;
    }
    Ok(())
}

/// Writes the file of a month and reads it again.
fn publish(store: &Database, month: &str, path: &Path) -> Result<()> {
    let mut rows = 0;
    write_atomic_with(path, |file| -> Result<()> {
        let mut packed = GzEncoder::new(file, Compression::default());
        writeln!(packed, "{COLUMNS}")?;
        rows = store.export_punctuality(month, MINIMUM as i64, &mut packed)?;
        packed.finish()?;
        Ok(())
    })?;
    // The end of the stream holds its checksum.
    let mut lines = BufReader::new(GzDecoder::new(File::open(path)?)).lines();
    let written = lines.try_fold(0, |count, line| line.map(|_| count + 1));
    if !written.as_ref().is_ok_and(|lines| *lines == rows + 1) {
        fs::remove_file(path)?;
        bail!("the file does not hold what was counted: {written:?} lines for {rows} rows");
    }
    Ok(())
}

/// Written after the end of its month.
fn is_final(path: &Path, month: &str) -> bool {
    let written = fs::metadata(path).and_then(|m| m.modified());
    written.is_ok_and(|t| month_of(local_day(crate::core::clock::unix(t)) - 1).as_str() > month)
}

/// Path of a published dataset. Only names produced by `export` are accepted.
pub fn dataset_path(dir: &Path, id: &str) -> Option<PathBuf> {
    let month = id.strip_prefix("punctuality-")?;
    let valid = month.len() == 7 && month.bytes().all(|b| b.is_ascii_digit() || b == b'-');
    valid.then(|| dir.join(format!("{id}{SUFFIX}"))).filter(|p| p.is_file())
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
            let name = entry.file_name().to_str()?.strip_suffix(SUFFIX)?.to_owned();
            let month = name.strip_prefix("punctuality-")?.to_owned();
            let metadata = entry.metadata().ok()?;
            Some(Dataset {
                kind: KIND,
                title: format!("Ponctualité par ligne, arrêt et heure, {}", french_month(&month)),
                period: month,
                format: "csv",
                bytes: metadata.len(),
                updated_at: metadata.modified().map_or(0, crate::core::clock::unix),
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
