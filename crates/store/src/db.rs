//! The single SQLite connection: WAL, foreign keys on, embedded migrations with
//! `PRAGMA user_version` (D55).

use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::Connection;

use crate::Result;

const MIGRATIONS: &[(u32, &str)] = &[(1, include_str!("../migrations/0001_init.sql"))];

/// The store: one connection serialized behind a mutex.
pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    /// Opens (creating if needed) the database at `path`, enables WAL and foreign keys and
    /// applies pending migrations. Idempotent.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(Duration::from_millis(5000))?;
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    /// Applies pending migrations; idempotent. Returns the resulting schema version.
    pub fn migrate(&self) -> Result<u32> {
        let mut conn = self.lock();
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
}
