//! Cross-cutting types: the router error model, surface/kind enums, pricing, naming,
//! descriptor validation and the settings snapshot source (glossary, D54).

pub mod auth;
pub mod budget;
pub mod error;
pub mod media;
pub mod naming;
pub mod price;
pub mod settings;
pub mod surface;
pub mod text;
pub mod validate;

pub use budget::{BudgetPeriod, window_start_ms};
pub use error::{ErrorKind, RouterError};
pub use media::{MediaOutput, extract_media_outputs, media_output_json};
pub use price::{Price, PriceRule, sort_price};
pub use settings::{SettingsSnapshot, SettingsSource};
pub use surface::{EntryKind, SettingKind, Surface, WireFormat};
