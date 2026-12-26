//! P4 named test: the internal-dependency allowlist of `spec/implementation-plan.md`
//! ("Allowed internal dependencies"), enforced via `cargo metadata`.

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use serde_json::Value;

const ALLOWED: &[(&str, &[&str])] = &[
    ("atomic-router-shared", &[]),
    ("atomic-router-config", &["atomic-router-shared"]),
    ("atomic-router-store", &["atomic-router-shared"]),
    ("atomic-router-provider-host", &["atomic-router-shared"]),
    (
        "atomic-router-telemetry",
        &[
            "atomic-router-shared",
            "atomic-router-store",
            "atomic-router-provider-host",
        ],
    ),
    (
        "atomic-router-catalog",
        &[
            "atomic-router-shared",
            "atomic-router-store",
            "atomic-router-provider-host",
        ],
    ),
    (
        "atomic-router-routing",
        &["atomic-router-shared", "atomic-router-catalog"],
    ),
    ("atomic-router-translation", &["atomic-router-shared"]),
    ("atomic-router-control-macros", &[]),
    ("atomic-router-admin-ui", &["atomic-router-control"]),
    (
        "atomic-router-control",
        &[
            "atomic-router-shared",
            "atomic-router-store",
            "atomic-router-catalog",
            "atomic-router-provider-host",
            "atomic-router-control-macros",
            "atomic-router-update",
            "atomic-router-telemetry-report",
        ],
    ),
    (
        "atomic-router-update",
        &[
            "atomic-router-shared",
            "atomic-router-config",
            "atomic-router-store",
        ],
    ),
    (
        "atomic-router-telemetry-report",
        &[
            "atomic-router-shared",
            "atomic-router-config",
            "atomic-router-store",
        ],
    ),
    (
        "atomic-router-ingress",
        &[
            "atomic-router-shared",
            "atomic-router-translation",
            "atomic-router-routing",
            "atomic-router-catalog",
            "atomic-router-provider-host",
            "atomic-router-telemetry",
        ],
    ),
    (
        "atomic-router-mcp",
        &[
            "atomic-router-shared",
            "atomic-router-catalog",
            "atomic-router-provider-host",
            "atomic-router-control",
            "atomic-router-telemetry",
            // dev-dependency for the large-catalog tools/list page test (D218)
            "atomic-router-store",
        ],
    ),
    ("atomic-router-provider-sdk", &[]),
    (
        "atomic-router-conformance",
        &[
            "atomic-router-shared",
            "atomic-router-provider-host",
            "atomic-router-translation",
        ],
    ),
    ("atomic-router-test-plugin", &["atomic-router-provider-sdk"]),
    (
        "atomic-router-provider-aimlapi",
        &["atomic-router-provider-sdk"],
    ),
    (
        "atomic-router-provider-openrouter",
        &["atomic-router-provider-sdk"],
    ),
    (
        "atomic-router-provider-fal",
        &["atomic-router-provider-sdk"],
    ),
    (
        "atomic-router-provider-monid",
        &["atomic-router-provider-sdk"],
    ),
    (
        "atomic-router-provider-hirebase",
        &["atomic-router-provider-sdk"],
    ),
    (
        "atomic-router-provider-atomic-mail",
        &["atomic-router-provider-sdk"],
    ),
    (
        "atomic-router-provider-jev",
        &["atomic-router-provider-sdk"],
    ),
    (
        "atomic-router-provider-jobs",
        &["atomic-router-provider-sdk"],
    ),
    (
        "atomic-router-test-dep-plugin",
        &["atomic-router-provider-sdk"],
    ),
];

fn metadata() -> Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata is JSON")
}

#[test]
fn p4_workspace_dependency_allowlist() {
    let metadata = metadata();
    let packages = metadata["packages"].as_array().expect("packages array");
    let workspace_names: BTreeSet<String> = packages
        .iter()
        .map(|package| package["name"].as_str().expect("package name").to_string())
        .collect();
    // The 28 workspace members of the layout table (26 + update + telemetry-report, D247, D250).
    assert_eq!(workspace_names.len(), 28, "{workspace_names:?}");

    let allowed: BTreeMap<&str, BTreeSet<&str>> = ALLOWED
        .iter()
        .map(|(name, deps)| (*name, deps.iter().copied().collect()))
        .collect();

    for package in packages {
        let name = package["name"].as_str().expect("package name");
        let deps: BTreeSet<String> = package["dependencies"]
            .as_array()
            .expect("dependencies array")
            .iter()
            .filter_map(|dep| dep["name"].as_str())
            .filter(|dep| dep.starts_with("atomic-router"))
            .map(str::to_string)
            .collect();
        if name == "atomic-router" {
            // The composition root may depend on every workspace crate except
            // `conformance` and `test-plugin`.
            let expected: BTreeSet<&str> = allowed.keys().copied().collect();
            for dep in &deps {
                assert!(
                    expected.contains(dep.as_str())
                        && dep != "atomic-router-conformance"
                        && dep != "atomic-router-test-plugin",
                    "atomic-router depends on forbidden crate {dep}"
                );
            }
            continue;
        }
        let Some(allowed_deps) = allowed.get(name) else {
            panic!("workspace crate {name} is not in the allowed dependency table");
        };
        for dep in &deps {
            assert!(
                allowed_deps.contains(dep.as_str()),
                "{name} depends on {dep}, outside the allowed table {allowed_deps:?}"
            );
        }
    }
}
