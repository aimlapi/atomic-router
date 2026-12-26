//! Captures the compile-time target triple for release asset selection (D247): the
//! updater never derives the platform from runtime `uname`.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = std::env::var("TARGET").expect("cargo sets TARGET for build scripts");
    println!("cargo:rustc-env=ATOMIC_ROUTER_TARGET={target}");
}
