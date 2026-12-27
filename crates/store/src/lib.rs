//! The single SQLite connection and schema; the only module that touches the database
//! (D55). Typed rows and queries for every table, plus the `SettingsSource` implementation
//! (D102).

pub mod aliases;
pub mod analytics;
pub mod catalog;
pub mod db;
pub mod oauth;
pub mod plugin_updates;
pub mod plugins;
pub mod records;
pub mod registries;
pub mod rows;
pub mod settings;

pub use catalog::{CatalogTimeoutDigest, EntryFilter, EntryMeta, timeout_row_hash};
pub use db::Db;

/// Errors surfaced by `store`.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("store data error: {0}")]
    Data(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;
