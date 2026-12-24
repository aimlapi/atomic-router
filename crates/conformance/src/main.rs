//! CLI: `atomic-router-conformance [--plugin] <plugin.wasm> [--dep <id>=<wasm>]...`
//! prints one line per check and exits 0 when all pass, 1 otherwise.
//!
//! Timing budgets default to the contract defaults (`describe_ms` 5 s, `install_ms`
//! 30 s, `first_event_ms` 30 s) and can be overridden with the environment variables
//! `ATOMIC_ROUTER_CONFORMANCE_DESCRIBE_MS`, `ATOMIC_ROUTER_CONFORMANCE_INSTALL_MS` and
//! `ATOMIC_ROUTER_CONFORMANCE_FIRST_EVENT_MS` (integer milliseconds, D146).

use std::path::PathBuf;

use atomic_router_conformance::{Budgets, DependencyMap};

fn usage() -> ! {
    eprintln!(
        "usage: atomic-router-conformance [--plugin] <plugin.wasm> [--dep <declared-id>=<wasm path>]..."
    );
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

fn parse_dep(spec: &str) -> (String, PathBuf) {
    let Some((id, path)) = spec.split_once('=') else {
        eprintln!("--dep expects <declared-id>=<wasm path>, got {spec:?}");
        std::process::exit(2);
    };
    if id.is_empty() || path.is_empty() {
        eprintln!("--dep expects <declared-id>=<wasm path>, got {spec:?}");
        std::process::exit(2);
    }
    (id.to_string(), PathBuf::from(path))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut path: Option<PathBuf> = None;
    let mut dependencies = DependencyMap::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--plugin" => {
                let Some(value) = args.get(index + 1) else {
                    usage();
                };
                path = Some(PathBuf::from(value));
                index += 2;
            }
            "--dep" => {
                let Some(value) = args.get(index + 1) else {
                    usage();
                };
                let (id, dep_path) = parse_dep(value);
                dependencies.insert(id, dep_path);
                index += 2;
            }
            arg if !arg.starts_with('-') && path.is_none() => {
                path = Some(PathBuf::from(arg));
                index += 1;
            }
            _ => usage(),
        }
    }
    let Some(path) = path else { usage() };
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
    let report = atomic_router_conformance::run_with_dependencies(&path, budgets, &dependencies);
    for line in report.lines() {
        println!("{line}");
    }
    std::process::exit(if report.all_passed() { 0 } else { 1 });
}
