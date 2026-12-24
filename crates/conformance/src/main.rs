//! CLI: `atomic-router-conformance [--plugin] <plugin.wasm>` prints one line per check
//! and exits 0 when all pass, 1 otherwise.
//!
//! Timing budgets default to the contract defaults (`describe_ms` 5 s, `install_ms`
//! 30 s, `first_event_ms` 30 s) and can be overridden with the environment variables
//! `ATOMIC_ROUTER_CONFORMANCE_DESCRIBE_MS`, `ATOMIC_ROUTER_CONFORMANCE_INSTALL_MS` and
//! `ATOMIC_ROUTER_CONFORMANCE_FIRST_EVENT_MS` (integer milliseconds, D146).

use std::path::PathBuf;

use atomic_router_conformance::Budgets;

fn usage() -> ! {
    eprintln!("usage: atomic-router-conformance [--plugin] <plugin.wasm>");
    std::process::exit(2);
}

fn env_ms(name: &str) -> Option<u64> {
    let value = std::env::var(name).ok()?;
    match value.parse() {
        Ok(ms) => Some(ms),
        Err(_) => {
            eprintln!("{name}: expected milliseconds as an integer, got {value:?}");
            std::process::exit(2);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = match args.as_slice() {
        [p] if !p.starts_with('-') => PathBuf::from(p),
        [flag, p] if flag == "--plugin" => PathBuf::from(p),
        _ => usage(),
    };
    let mut budgets = Budgets::default();
    if let Some(ms) = env_ms("ATOMIC_ROUTER_CONFORMANCE_DESCRIBE_MS") {
        budgets.describe_ms = ms;
    }
    if let Some(ms) = env_ms("ATOMIC_ROUTER_CONFORMANCE_INSTALL_MS") {
        budgets.install_ms = ms;
    }
    if let Some(ms) = env_ms("ATOMIC_ROUTER_CONFORMANCE_FIRST_EVENT_MS") {
        budgets.first_event_ms = ms;
    }
    let report = atomic_router_conformance::run_with(&path, budgets);
    for line in report.lines() {
        println!("{line}");
    }
    std::process::exit(if report.all_passed() { 0 } else { 1 });
}
