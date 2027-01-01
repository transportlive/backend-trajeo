//! SQLite in WAL mode: one writer connection, a few readers.
//!
//! Only the connection and the migrations are here. Each module adds its own
//! queries to `Database` in its `repository.rs`, the only place with SQL. All
//! calls block: run them through `Core::store`.

use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use rusqlite::functions::FunctionFlags;
use rusqlite::types::ToSql;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior};
use tracing::warn;

/// What brings a database from each version to the next, from the version 1 on.
const MIGRATIONS: [&str; 12] = [
    include_str!("migrate_2.sql"),
    include_str!("migrate_3.sql"),
    include_str!("migrate_4.sql"),
    include_str!("migrate_5.sql"),
    include_str!("migrate_6.sql"),
    include_str!("migrate_7.sql"),
    include_str!("migrate_8.sql"),
    include_str!("migrate_9.sql"),
    include_str!("migrate_10.sql"),
    include_str!("migrate_11.sql"),
    include_str!("migrate_12.sql"),
    include_str!("migrate_13.sql"),
];
const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64 + 1;

const READERS: usize = 3;
pub const DAY_SECONDS: i64 = 86_400;

#[derive(Debug)]
pub enum StoreError {
    Conflict,
    Other(anyhow::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Conflict => f.write_str("already exists"),
            Self::Other(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Conflict => None,
            Self::Other(error) => error.source(),
        }
    }
}

impl From<anyhow::Error> for StoreError {
    fn from(error: anyhow::Error) -> Self {
        Self::Other(error)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Other(error.into())
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(error: serde_json::Error) -> Self {
        Self::Other(error.into())
    }
}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Other(error.into())
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

pub struct Database {
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next: AtomicUsize,
}

/// Creates the file for its owner only, or restricts an older one.
fn make_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    for suffix in ["", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match std::fs::set_permissions(&name, std::fs::Permissions::from_mode(0o600)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

fn connect(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON; PRAGMA cache_size = -2000;",
    )?;
    // The one of SQLite leaves the letters with an accent as they are.
    db.create_scalar_function(
        "lower_all",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |call| Ok(call.get::<String>(0)?.to_lowercase()),
    )?;
    Ok(db)
}

/// Unique constraint violations become `Conflict`.
pub(crate) fn unique(result: rusqlite::Result<usize>) -> Result<()> {
    match result {
        Ok(_) => Ok(()),
        Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) => {
            Err(StoreError::Conflict)
        }
        Err(e) => Err(e.into()),
    }
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        make_private(path)?;
        let mut db = connect(path)?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let scripts: &[&str] = match version {
            0 => &[include_str!("schema.sql")],
            1..=SCHEMA_VERSION => &MIGRATIONS[version as usize - 1..],
            other => return Err(anyhow::anyhow!("unknown database version {other}").into()),
        };
        if !scripts.is_empty() {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            scripts.iter().try_for_each(|script| tx.execute_batch(script))?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        let readers = (0..READERS).map(|_| connect(path).map(Mutex::new)).collect::<Result<_>>()?;
        Ok(Self { writer: Mutex::new(db), readers, next: AtomicUsize::new(0) })
    }

    pub(crate) fn write(&self) -> MutexGuard<'_, Connection> {
        self.writer.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn read(&self) -> MutexGuard<'_, Connection> {
        let first = self.next.fetch_add(1, Ordering::Relaxed);
        for i in 0..READERS {
            if let Ok(db) = self.readers[(first + i) % READERS].try_lock() {
                return db;
            }
        }
        self.readers[first % READERS].lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn list<T>(
        &self,
        sql: &str,
        values: &[&dyn ToSql],
        map: fn(&Row) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let db = self.read();
        let mut statement = db.prepare_cached(sql)?;
        let rows = statement.query_map(values, map)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn one<T>(
        &self,
        sql: &str,
        values: &[&dyn ToSql],
        map: fn(&Row) -> rusqlite::Result<T>,
    ) -> Result<Option<T>> {
        Ok(self.read().prepare_cached(sql)?.query_row(values, map).optional()?)
    }

    /// The same after an account was erased: it is gone all the same, and the hourly
    /// pass tries again.
    pub fn compact_or_warn(&self) {
        match self.compact() {
            Ok(true) => {}
            Ok(false) => warn!("deleted rows stay in the journal of the database for now"),
            Err(error) => warn!(%error, "database not compacted"),
        }
    }

    /// Makes deletions final on the disk. `false` when a reader was in the way: to
    /// be tried again. SQLite says it in a column, not as an error.
    pub fn compact(&self) -> Result<bool> {
        // Until then, deleted rows can still be read in the write-ahead log.
        let busy: i64 =
            self.write().query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        Ok(busy == 0)
    }
}

#[cfg(test)]
mod tests;
