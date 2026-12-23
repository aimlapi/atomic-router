//! Provider conformance kit: runs the contract matrix against any `.wasm` plugin
//! (implementation-plan "Provider conformance kit", D107).
//!
//! Library entry: [`run`] returns a [`Report`] with one [`Check`] per item; the CLI
//! (`main.rs`) prints one line per check and exits 0 when every check passes.

pub mod matrix;

pub use matrix::{Check, Report, run};
