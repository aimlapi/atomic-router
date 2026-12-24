//! P6/D145: the provider conformance kit passes against the built network provider
//! plugin wasms (D145): the stub host is allowlisted and the stub answers the plugins'
//! upstream API paths, so no real upstream is called.
//!
//! The test is about contract/surface conformance, not host speed: the runner's cold
//! wasmtime compile can exceed the default 5 s `describe_ms`/30 s `install_ms` budgets
//! (D146), so it uses generous timing budgets and keeps every other check unchanged.

use std::path::{Path, PathBuf};

use atomic_router_conformance::{Budgets, DependencyMap};

const PLUGINS: [(&str, &str); 8] = [
    (
        "atomic-router-provider-hirebase",
        "atomic_router_provider_hirebase.wasm",
    ),
    (
        "atomic-router-provider-monid",
        "atomic_router_provider_monid.wasm",
    ),
    (
        "atomic-router-provider-openrouter",
        "atomic_router_provider_openrouter.wasm",
    ),
    (
        "atomic-router-provider-fal",
        "atomic_router_provider_fal.wasm",
    ),
    (
        "atomic-router-provider-aimlapi",
        "atomic_router_provider_aimlapi.wasm",
    ),
    (
        "atomic-router-provider-atomic-mail",
        "atomic_router_provider_atomic_mail.wasm",
    ),
    (
        "atomic-router-provider-jev",
        "atomic_router_provider_jev.wasm",
    ),
    (
        "atomic-router-provider-jobs",
        "atomic_router_provider_jobs.wasm",
    ),
];

/// Generous budgets for the real network-plugin wasms on a cold runner (2 minutes each).
const NETWORK_BUDGETS: Budgets = Budgets {
    describe_ms: 120_000,
    install_ms: 120_000,
    first_event_ms: 120_000,
};

/// The `jobs` combo plugin's three declared dependencies mapped to their local wasm builds
/// (D148, D151); the kit's `dependencies`/`call_plugin` checks consume this map (other
/// plugins ignore it).
fn jobs_dependency_map() -> DependencyMap {
    [
        (
            "github:aimlapi/atomic-router:atomic_router_provider_hirebase.wasm",
            "atomic_router_provider_hirebase.wasm",
        ),
        (
            "github:aimlapi/atomic-router:atomic_router_provider_atomic_mail.wasm",
            "atomic_router_provider_atomic_mail.wasm",
        ),
        (
            "github:aimlapi/atomic-router:atomic_router_provider_jev.wasm",
            "atomic_router_provider_jev.wasm",
        ),
    ]
    .into_iter()
    .map(|(dependency, file)| (dependency.to_string(), wasm_path(file)))
    .collect()
}

fn wasm_path(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/wasm32-wasip2/release")
        .join(file)
}

#[test]
fn p6_conformance_against_provider_plugins() {
    for (package, file) in PLUGINS {
        let path = wasm_path(file);
        if !path.exists() {
            panic!(
                "provider wasm missing at {}; build it with:\n  cargo build --release --target wasm32-wasip2 -p {package}",
                path.display()
            );
        }
        let report = atomic_router_conformance::run_with_dependencies(
            &path,
            NETWORK_BUDGETS,
            &jobs_dependency_map(),
        );
        assert!(
            report.all_passed(),
            "conformance kit failed for {package} ({}):\n{}\nbudgets: describe_ms={} ms install_ms={} ms first_event_ms={} ms",
            path.display(),
            report.lines().join("\n"),
            NETWORK_BUDGETS.describe_ms,
            NETWORK_BUDGETS.install_ms,
            NETWORK_BUDGETS.first_event_ms
        );
    }
}
