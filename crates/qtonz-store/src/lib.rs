//! # qtonz-store
//!
//! SQLite persistence layer. The schema is specified in `docs/04-database-schema.md`
//! and lives in `migrations/`. Phase 3 uses the identity, peer-address,
//! unknown-device and connection-log tables; later phases use the rest.
//!
//! Access model: one connection in WAL mode behind a mutex. Async callers use
//! [`Store::run`], which executes the closure on the blocking thread pool.

pub mod backup;
pub mod error;
pub mod migrate;
pub mod repo;

use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing::info;

pub use error::StoreError;

pub struct Store {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

impl Store {
    /// Open (creating if needed) the database at `path`, apply PRAGMAs and migrations.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn, Some(path.to_path_buf()))
    }

    /// In-memory database (tests).
    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::init(Connection::open_in_memory()?, None)
    }

    fn init(conn: Connection, path: Option<PathBuf>) -> Result<Self, StoreError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA temp_store = MEMORY;",
        )?;
        let applied = migrate::run(&conn)?;
        if applied > 0 {
            info!(applied, "database migrations applied");
        }
        Ok(Self {
            conn: Mutex::new(conn),
            path,
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Run a closure with the connection (synchronous).
    pub fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let guard = self.conn.lock().map_err(|_| StoreError::Poisoned)?;
        f(&guard)
    }

    /// Run a closure inside a transaction (synchronous).
    pub fn with_tx<T>(
        &self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut guard = self.conn.lock().map_err(|_| StoreError::Poisoned)?;
        let tx = guard.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// Run a closure on the blocking pool (async callers).
    pub async fn run<T, F>(self: &Arc<Self>, f: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, StoreError> + Send + 'static,
    {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.with_conn(f))
            .await
            .map_err(|e| StoreError::Internal(e.to_string()))?
    }

    /// Run a closure inside a transaction on the blocking pool.
    pub async fn run_tx<T, F>(self: &Arc<Self>, f: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&rusqlite::Transaction<'_>) -> Result<T, StoreError> + Send + 'static,
    {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.with_tx(f))
            .await
            .map_err(|e| StoreError::Internal(e.to_string()))?
    }

    /// Consistent copy of the live database to `dest` (SQLite online backup API).
    pub fn backup_to(&self, dest: &Path) -> Result<(), StoreError> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let guard = self.conn.lock().map_err(|_| StoreError::Poisoned)?;
        let mut dst = Connection::open(dest)?;
        let b = rusqlite::backup::Backup::new(&guard, &mut dst)?;
        b.run_to_completion(256, std::time::Duration::from_millis(0), None)?;
        Ok(())
    }

    /// Replace the live database contents with a backup file, then re-run migrations.
    pub fn restore_from(&self, src: &Path) -> Result<(), StoreError> {
        let source = Connection::open_with_flags(src, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let found = migrate::user_version(&source)?;
        if found > migrate::LATEST_VERSION {
            return Err(StoreError::NewerSchema {
                found,
                supported: migrate::LATEST_VERSION,
            });
        }
        let mut guard = self.conn.lock().map_err(|_| StoreError::Poisoned)?;
        {
            let b = rusqlite::backup::Backup::new(&source, &mut guard)?;
            b.run_to_completion(256, std::time::Duration::from_millis(0), None)?;
        }
        migrate::run(&guard)?;
        Ok(())
    }

    pub fn user_version(&self) -> Result<u32, StoreError> {
        self.with_conn(|c| Ok(migrate::user_version(c)?))
    }
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_migrates_in_memory() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.user_version().unwrap(), migrate::LATEST_VERSION);
        // Every table from the design doc exists.
        let count: i64 = s
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'messages_fts%'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(count >= 30, "expected the full schema, got {count} tables");
    }

    #[test]
    fn opens_file_twice_without_reapplying() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("data").join("qtonz.db");
        {
            let s = Store::open(&p).unwrap();
            assert_eq!(s.user_version().unwrap(), migrate::LATEST_VERSION);
        }
        let s = Store::open(&p).unwrap();
        assert_eq!(s.user_version().unwrap(), migrate::LATEST_VERSION);
        assert!(p.exists());
    }

    #[test]
    fn refuses_newer_database() {
        let s = Store::open_in_memory().unwrap();
        s.with_conn(|c| Ok(c.pragma_update(None, "user_version", 999)?))
            .unwrap();
        let err = s.with_conn(migrate::run).unwrap_err();
        assert!(matches!(err, StoreError::NewerSchema { .. }));
    }
}
