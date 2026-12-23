//! CLI: `atomic-router-conformance [--plugin] <plugin.wasm>` prints one line per check
//! and exits 0 when all pass, 1 otherwise.

use std::path::PathBuf;

fn usage() -> ! {
    eprintln!("usage: atomic-router-conformance [--plugin] <plugin.wasm>");
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = match args.as_slice() {
        [p] if !p.starts_with('-') => PathBuf::from(p),
        [flag, p] if flag == "--plugin" => PathBuf::from(p),
        _ => usage(),
    };
    let report = atomic_router_conformance::run(&path);
    for line in report.lines() {
        println!("{line}");
    }
    std::process::exit(if report.all_passed() { 0 } else { 1 });
}
