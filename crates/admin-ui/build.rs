//! Rebuild this crate whenever the embedded SPA (`ui/dist`) changes (D131) — `include_dir!`
//! reads the directory at compile time and cargo does not track that by itself.

fn main() {
    println!("cargo:rerun-if-changed=../../ui/dist");
}
