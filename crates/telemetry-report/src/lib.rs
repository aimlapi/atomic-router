//! Anonymous usage telemetry for atomic-router (D250): the neutral
//! `atomic_router.usage/1` daily snapshot, install-id state, the four wire serializers
//! (`posthog-v1`, `posthog-legacy`, `otlp-json`, `json`), the sender and its background
//! task, and the `TelemetryInfo` view.
//!
//! Shapes and packet: `spec/data-shapes.md` §2 `[telemetry]` and §6 (telemetry ops);
//! privacy: `docs/privacy.md`; behaviour: ADR D250. This crate is a scaffold: the
//! implementation stream fills it in.

/// Scaffold marker: the crate compiles and is wired into the workspace.
pub fn crate_ready() -> bool {
    true
}

/// Keeps the scaffold's pinned dependencies referenced until the implementation lands.
#[allow(dead_code)]
fn scaffold_deps() {
    let _ = std::any::type_name::<atomic_router_config::schema::TelemetryConfig>();
    let _ = std::any::type_name::<atomic_router_store::Db>();
    let _ = std::any::type_name::<reqwest::Client>();
    let _ = std::any::type_name::<uuid::Uuid>();
}
