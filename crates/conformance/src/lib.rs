//! Provider conformance kit: runs the contract matrix against any `.wasm` plugin
//! (implementation-plan "Provider conformance kit", D107).
//!
//! Library entry: [`run`] returns a [`Report`] with one [`Check`] per item using the
//! default [`Budgets`]; [`run_with`] takes caller-supplied [`Budgets`] (for slow hosts
//! that still need contract conformance); [`run_with_dependencies`] adds a `--dep` style
//! dependency map (D148). The CLI (`main.rs`) prints one line per check and exits 0 when
//! every check passes.

pub mod matrix;

pub use matrix::{Budgets, Check, DependencyMap, Report, run, run_with, run_with_dependencies};
