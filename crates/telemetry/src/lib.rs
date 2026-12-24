//! Telemetry: request/attempt records, cost computation and the bounded async writer
//! (data-shapes §8, D55, D62, D68, D89, D105, D109).

pub mod cost;
pub mod prune;
pub mod writer;

pub use cost::{Usage, compute_cost};
pub use writer::{
    AttemptBuffer, AttemptDraft, CallTracker, PromptBreakdown, RequestDraft, Telemetry,
};
