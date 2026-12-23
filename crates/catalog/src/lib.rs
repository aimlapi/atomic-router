//! Descriptor ingestion, catalog snapshot, aliases, FTS5 search and refresh (P1, P2, P4).

pub mod ingest;
pub mod snapshot;

pub use ingest::{Prepared, prepare, validate_descriptor, write_catalog};
pub use snapshot::descriptor_json;
