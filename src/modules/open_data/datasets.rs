//! Files of the public datasets.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::Result;

use super::response::Dataset;
use crate::core::database::Database;
use crate::core::time::{Day, local_day, month_of};

/// Cells with fewer passages are not published.
pub const MINIMUM_PASSAGES: i64 = 5;

const KIND: &str = "punctuality";
const METHOD: &str = "Données dérivées, non officielles. Passages mesurés par l’opérateur à chaque arrêt, \
regroupés par mois, ligne, arrêt et heure locale. À l’heure : moins de 3 min de retard et moins de 1 min \
d’avance. Les cases de moins de 5 passages sont omises. Les passages pendant une interruption de la \
collecte manquent. Un mois est publié une seule fois, lorsqu’il est terminé.";

/// Writes one CSV file per finished month, once. Versions of a month in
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
    written.is_ok_and(|t| month_of(local_day(crate::core::clock::unix(t)) - 1).as_str() > month)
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
