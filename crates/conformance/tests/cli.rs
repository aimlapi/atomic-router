//! F13: the `atomic-router-conformance` CLI binary — argument forms (`--plugin`, positional,
//! `--dep`), environment budget overrides, the usage errors (exit 2), a passing run against
//! the test-plugin wasm (exit 0, `ok` lines) and a failing run against a non-component
//! file (exit 1, `FAIL` lines).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_atomic-router-conformance");

fn test_plugin_wasm_path() -> PathBuf {
    if let Ok(path) = std::env::var("ATOMIC_ROUTER_TEST_PLUGIN") {
        return PathBuf::from(path);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/wasm32-wasip2/release/atomic_router_test_plugin.wasm")
}

fn run(args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new(BIN);
    command.args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("run conformance CLI")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn cli_passes_test_plugin_and_covers_arg_forms_and_env_budgets() {
    let wasm = test_plugin_wasm_path();
    assert!(
        wasm.exists(),
        "test plugin wasm missing at {}; build it with:\n  cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin",
        wasm.display()
    );
    let wasm_text = wasm.to_string_lossy().into_owned();

    // Positional plugin path + env budget overrides.
    let output = run(
        &[&wasm_text],
        &[
            ("ATOMIC_ROUTER_CONFORMANCE_DESCRIBE_MS", "120000"),
            ("ATOMIC_ROUTER_CONFORMANCE_INSTALL_MS", "120000"),
            ("ATOMIC_ROUTER_CONFORMANCE_FIRST_EVENT_MS", "120000"),
        ],
    );
    let out = stdout(&output);
    assert!(
        output.status.success(),
        "CLI failed ({}):\nstdout:\n{out}\nstderr:\n{}",
        output.status,
        stderr(&output)
    );
    assert!(out.lines().any(|line| line.starts_with("ok ")), "{out}");
    assert!(!out.contains("FAIL "), "{out}");

    // `--plugin <path>` form and `--dep <declared-id>=<wasm>` parsing.
    let output = run(
        &[
            "--plugin",
            &wasm_text,
            "--dep",
            &format!("local:unused={wasm_text}"),
        ],
        &[],
    );
    assert!(
        output.status.success(),
        "CLI --plugin/--dep failed: {}",
        stderr(&output)
    );
}

#[test]
fn cli_fails_with_fail_lines_for_a_non_component() {
    let dir = tempfile_dir();
    let bad = dir.join("not-a-component.wasm");
    std::fs::write(&bad, b"not wasm bytes").expect("write bad wasm");
    let output = run(&[bad.to_str().unwrap()], &[]);
    let out = stdout(&output);
    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout:\n{out}\nstderr:\n{}",
        stderr(&output)
    );
    assert!(out.lines().any(|line| line.starts_with("FAIL ")), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_usage_and_env_errors_exit_2() {
    // No arguments → usage.
    let output = run(&[], &[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("usage:"), "{}", stderr(&output));

    // Unknown flag → usage.
    let output = run(&["--nope", "x"], &[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("usage:"), "{}", stderr(&output));

    // `--plugin` without a value → usage.
    let output = run(&["--plugin"], &[]);
    assert_eq!(output.status.code(), Some(2));

    // `--dep` without `=` and with an empty half both exit 2 naming the expected form.
    for spec in ["no-equals", "=path", "id="] {
        let output = run(&["some.wasm", "--dep", spec], &[]);
        assert_eq!(output.status.code(), Some(2), "spec {spec}");
        assert!(
            stderr(&output).contains("--dep expects"),
            "spec {spec}: {}",
            stderr(&output)
        );
    }
    // `--dep` without a value → usage.
    let output = run(&["some.wasm", "--dep"], &[]);
    assert_eq!(output.status.code(), Some(2));

    // Non-integer budget env variable → exit 2 naming the variable.
    let output = run(
        &["some.wasm"],
        &[("ATOMIC_ROUTER_CONFORMANCE_DESCRIBE_MS", "soon")],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("ATOMIC_ROUTER_CONFORMANCE_DESCRIBE_MS"),
        "{}",
        stderr(&output)
    );
}

fn tempfile_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("conformance-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}
