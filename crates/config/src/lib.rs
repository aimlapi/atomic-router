//! Boot config: the schema (`config/default.toml` embedded), first-boot write, path
//! resolution, validation and bootstrap order (data-shapes §2, D45, D71, D82, D101, D105).

pub mod bootstrap;
pub mod schema;

pub use schema::{Config, ConfigError, DEFAULT_CONFIG, LimitsConfig};
