//! P6/D145: the provider conformance kit passes against the built network provider
//! plugin wasms (D145): the stub host is allowlisted and the stub answers the plugins'
//! upstream API paths, so no real upstream is called.

use std::path::{Path, PathBuf};

const PLUGINS: [(&str, &str); 5] = [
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
];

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
        let report = atomic_router_conformance::run(&path);
        assert!(
            report.all_passed(),
            "conformance kit failed for {package}:\n{}",
            report.lines().join("\n")
        );
    }
}
