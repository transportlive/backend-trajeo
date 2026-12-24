//! The index in use. The file can be replaced while the server runs, by moving
//! another one over it; writing into it would disturb the searches in progress.

use std::fs::Metadata;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tracing::{info, warn};

use super::AddressIndex;

/// What tells one version of the file from another.
type Identity = (u64, u64, i64, i64);

fn identity(m: &Metadata) -> Identity {
    (m.ino(), m.len(), m.mtime(), m.mtime_nsec())
}

/// Follows every reference before an index is adopted: its checksum says that
/// the copy is complete, not that it was well made. The readers of the index
/// panic on what points outside of it.
fn tried(index: AddressIndex) -> std::io::Result<AddressIndex> {
    let damaged = || std::io::Error::new(ErrorKind::InvalidData, "address index does not hold");
    catch_unwind(AssertUnwindSafe(|| index.check())).map_err(|_| damaged())??;
    Ok(index)
}

#[derive(Default)]
struct Current {
    /// The file read last, even if it was not usable: it is not tried again.
    seen: Option<Identity>,
    index: Option<Arc<AddressIndex>>,
}

pub struct AddressBook {
    path: PathBuf,
    current: Mutex<Current>,
}

impl AddressBook {
    pub fn new(path: PathBuf) -> Self {
        Self { path, current: Mutex::default() }
    }

    /// The index, opened again when its file has changed. `None` when there is
    /// none. A damaged new file does not take the place of a good one. Blocking.
    pub fn get(&self) -> Option<Arc<AddressIndex>> {
        let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        let metadata = match std::fs::metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) => {
                if error.kind() == ErrorKind::NotFound {
                    *current = Current::default();
                }
                return current.index.clone();
            }
        };
        let found = Some(identity(&metadata));
        if current.seen != found {
            current.seen = found;
            match AddressIndex::open(&self.path).and_then(tried) {
                Ok(index) => {
                    info!(bytes = metadata.len(), "address index opened");
                    current.index = Some(Arc::new(index));
                }
                Err(error) => warn!(%error, "address index not usable"),
            }
        }
        current.index.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_file_is_opened_and_a_damaged_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("addresses.idx");
        let book = AddressBook::new(path.clone());
        assert!(book.get().is_none());
        let build = |street: &str| {
            let csv = format!(
                "EPSG:4326_lat,EPSG:4326_lon,house_number,municipality_name_de,municipality_name_fr,\
                 municipality_name_nl,postcode,postname_fr,street_id,streetname_de,streetname_fr,\
                 streetname_nl,status\n50.46,4.86,12,,Namur,,5000,Namur,1,,{street},,current\n"
            );
            let temporary = dir.path().join("new.idx");
            super::super::build::from_csv(csv.as_bytes(), &temporary).unwrap();
            std::fs::rename(temporary, &path).unwrap();
        };
        let first = |query: &str| {
            let hits = book.get().unwrap().search(query, None, 1).unwrap();
            hits.first().map(|h| h.label.clone())
        };
        build("Rue de Fer");
        assert_eq!(first("rue de fer 12").as_deref(), Some("Rue de Fer 12, 5000 Namur"));
        build("Rue Neuve");
        assert_eq!(first("rue neuve 12").as_deref(), Some("Rue Neuve 12, 5000 Namur"));
        let damaged = dir.path().join("damaged");
        std::fs::write(&damaged, "damaged").unwrap();
        std::fs::rename(damaged, &path).unwrap();
        assert_eq!(first("rue neuve 12").as_deref(), Some("Rue Neuve 12, 5000 Namur"));
        std::fs::remove_file(&path).unwrap();
        assert!(book.get().is_none());
    }
}
