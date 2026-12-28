//! The single SQLite connection: WAL, foreign keys on, embedded migrations with
//! `PRAGMA user_version` (D55).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::Result;

/// How long SQLite waits on a lock held by another process before returning
/// `SQLITE_BUSY`. Long enough for a busy router process (including coverage-instrumented
/// CI runners) to finish its write transaction.
const SQLITE_BUSY_TIMEOUT_MS: u64 = 30_000;

const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("../migrations/0001_init.sql")),
    (2, include_str!("../migrations/0002_prompt_breakdown.sql")),
    (3, include_str!("../migrations/0003_media_output.sql")),
    (
        4,
        include_str!("../migrations/0004_dynamic_catalogs_dependencies.sql"),
    ),
    (5, include_str!("../migrations/0005_analytics.sql")),
    (6, include_str!("../migrations/0006_timeout_ms.sql")),
    (7, include_str!("../migrations/0007_registries.sql")),
    (8, include_str!("../migrations/0008_plugin_updates.sql")),
    (9, include_str!("../migrations/0009_oauth.sql")),
    (
        10,
        include_str!("../migrations/0010_descriptor_snapshot.sql"),
    ),
    (11, include_str!("../migrations/0011_fts_meta.sql")),
    (
        12,
        include_str!("../migrations/0012_plugin_source_tags_asset.sql"),
    ),
];

/// WAL size bound set on open (D298): 64 MiB; a checkpoint truncates it to 0 after a
/// catalog ingest commits.
pub const JOURNAL_SIZE_LIMIT_BYTES: i64 = 67_108_864;

/// Mode of the database and its sidecar files (`-wal`, `-shm`) (D135).
pub const STATE_FILE_MODE: u32 = 0o600;

/// The store: one writer connection serialized behind a mutex plus a dedicated
/// read-only WAL reader connection for analytics queries (D251).
pub struct Db {
    conn: Mutex<Connection>,
    reader: Mutex<Connection>,
    path: PathBuf,
    /// Bumped on every catalog write; keys the in-memory entry-metadata cache (H-2).
    catalog_generation: AtomicU64,
    /// Diagnostic count of `entries` rows loaded by catalog reads (H-2 tests).
    entry_rows_read: AtomicU64,
}

impl Db {
    /// Opens (creating if needed) the database at `path`, enables WAL and foreign keys and
    /// applies pending migrations. Idempotent. The database and its `-wal`/`-shm` sidecars
    /// are owned by the operator: created `0600` and tightened on every open (D135).
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        create_private_file(path)?;
        let conn = Connection::open(path)?;
        let db = Self::from_connection(conn, path.to_path_buf())?;
        db.tighten_state_permissions()?;
        Ok(db)
    }

    fn from_connection(mut conn: Connection, path: PathBuf) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(Duration::from_millis(SQLITE_BUSY_TIMEOUT_MS))?;
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        conn.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT_BYTES)?;
        migrate_conn(&mut conn)?;
        let reader = open_reader(&path)?;
        Ok(Self {
            conn: Mutex::new(conn),
            reader: Mutex::new(reader),
            path,
            catalog_generation: AtomicU64::new(0),
            entry_rows_read: AtomicU64::new(0),
        })
    }

    /// Sets the database file and its existing `-wal`/`-shm` sidecars to mode `0600`
    /// (no-op on non-Unix). Called on open; boot calls it again after the first writes.
    /// Fails when an existing state file cannot be chmodded (the 0600 promise is enforced).
    pub fn tighten_state_permissions(&self) -> Result<()> {
        tighten_state_file(&self.path)?;
        Ok(())
    }

    /// Applies pending migrations; idempotent. Returns the resulting schema version.
    pub fn migrate(&self) -> Result<u32> {
        let mut conn = self.lock();
        migrate_conn(&mut conn)
    }

    /// The schema version stored in `PRAGMA user_version`.
    pub fn user_version(&self) -> Result<u32> {
        let conn = self.lock();
        Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The dedicated read-only WAL reader connection (analytics reads, D251); never the
    /// writer connection, so a long read does not block ingress or telemetry inserts.
    pub fn reader(&self) -> MutexGuard<'_, Connection> {
        self.reader
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The reader mutex itself (analytics bounds reader acquisition by the query deadline).
    pub(crate) fn reader_mutex(&self) -> &Mutex<Connection> {
        &self.reader
    }

    /// Monotonic counter bumped after every catalog write (entries/models/skills/plugin
    /// rows); in-memory catalog caches key on it (H-2).
    pub fn catalog_generation(&self) -> u64 {
        self.catalog_generation.load(Ordering::Acquire)
    }

    /// Must be called after a catalog-changing transaction commits.
    pub(crate) fn bump_catalog_generation(&self) {
        self.catalog_generation.fetch_add(1, Ordering::Release);
    }

    /// Truncates the WAL after a large catalog ingest (D298), best-effort: a busy WAL
    /// (an active reader) is left for SQLite's next autocheckpoint.
    pub fn truncate_wal(&self) {
        let conn = self.lock();
        let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }

    /// Number of `entries` rows loaded by catalog reads since the last reset (H-2 tests).
    pub fn entry_rows_read(&self) -> u64 {
        self.entry_rows_read.load(Ordering::Relaxed)
    }

    pub fn reset_entry_rows_read(&self) {
        self.entry_rows_read.store(0, Ordering::Relaxed);
    }

    pub(crate) fn count_entry_rows_read(&self, count: usize) {
        self.entry_rows_read
            .fetch_add(count as u64, Ordering::Relaxed);
    }
}

fn migrate_conn(conn: &mut Connection) -> Result<u32> {
    let tx = conn.transaction()?;
    let mut version: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    for (target, sql) in MIGRATIONS {
        if *target > version {
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", *target)?;
            version = *target;
        }
    }
    tx.commit()?;
    Ok(version)
}

/// Opens the dedicated read-only reader connection: `SQLITE_OPEN_READ_ONLY`,
/// `PRAGMA query_only = ON`, the same busy timeout and the analytics SQL functions.
fn open_reader(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_millis(SQLITE_BUSY_TIMEOUT_MS))?;
    conn.pragma_update(None, "query_only", "ON")?;
    crate::analytics::register_functions(&conn)?;
    Ok(conn)
}

/// Creates the database file `0600` before SQLite opens it when it does not exist yet.
#[cfg(unix)]
fn create_private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(STATE_FILE_MODE)
        .open(path)
    {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(not(unix))]
fn create_private_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Tightens `path`, `path-wal` and `path-shm` to `0600` when they exist (Unix only); an
/// error is returned for the first existing file that cannot be chmodded.
#[cfg(unix)]
fn tighten_state_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for suffix in ["", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        let file = PathBuf::from(name);
        if file.exists() {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(STATE_FILE_MODE))?;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn tighten_state_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}
