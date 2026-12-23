//! P6 named test: the provider conformance kit passes against the built test-plugin wasm
//! (implementation-plan "Provider conformance kit").

use std::path::{Path, PathBuf};

fn test_plugin_wasm_path() -> PathBuf {
    if let Ok(path) = std::env::var("ATOMIC_ROUTER_TEST_PLUGIN") {
        return PathBuf::from(path);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/wasm32-wasip2/release/atomic_router_test_plugin.wasm")
}

#[test]
fn p6_conformance_against_test_plugin() {
    let path = test_plugin_wasm_path();
    if !path.exists() {
        panic!(
            "test plugin wasm missing at {}; build it with:\n  cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin",
            path.display()
        );
    }
    let report = atomic_router_conformance::run(&path);
    assert!(
        report.all_passed(),
        "conformance kit failed:\n{}",
        report.lines().join("\n")
    );
}
