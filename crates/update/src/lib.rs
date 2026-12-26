//! Self-update for atomic-router (D247): GitHub release check (stable web redirect /
//! prerelease REST list with ETag), minisign Ed25519 verification of `SHA256SUMS`, staged
//! download + `--version` check, apply/restart (exit 75 under a service supervisor, `execv`
//! in the foreground), crash-loop guard and the post-update default-plugin refresh.
//!
//! Shapes and ops: `spec/data-shapes.md` §2 `[update]` and §6 (update ops, `UpdateInfo`);
//! behaviour: ADR D247. This crate is a scaffold: the implementation stream fills it in.

/// Scaffold marker: the crate compiles and is wired into the workspace.
pub fn crate_ready() -> bool {
    true
}

/// Keeps the scaffold's pinned dependencies referenced until the implementation lands.
#[allow(dead_code)]
fn scaffold_deps() {
    let _ = std::any::type_name::<atomic_router_config::schema::UpdateConfig>();
    let _ = std::any::type_name::<atomic_router_store::Db>();
    let _ = std::any::type_name::<reqwest::Client>();
    let _ = std::any::type_name::<uuid::Uuid>();
}
