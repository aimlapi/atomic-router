# Wasm runtime for provider modules

*2026-12-21*

## Question

Providers are WebAssembly modules that carry the whole connector and expose their models and
tools. What should host them, and what is the state of the toolchain?

## Findings

- **WASI timeline** (<https://wasi.dev/>): 0.1 → 0.2 (stable, fully on the Component Model) →
  **0.3.0, released 2026-06-11**. WASI 0.3 adds native async to the Component Model (async
  moved down from `wasi:io` into the Component Model itself). 0.2 remains supported.
- crates.io versions on 2026-12-21:
  - `wasmtime` **52.0.0**, `wasmtime-wasi` 52.0.0 (updated today; ~53M / ~17M downloads).
  - `wit-bindgen` 0.64.1 (2026-12-11) — typed WIT bindings for guests/hosts.
  - `cargo-component` 0.21.1 — last publish **2025-03-18**; tooling cadence lags the runtime.
  - `extism` 1.42.0 (2026-12-07, ~1M downloads) — plugin framework on top of wasm; JSON-ish
    host functions, less typed.
- Options weighed:
  1. **Wasmtime + Component Model + WIT directly** — typed contract, native streams with
     WASI 0.3 async, no extra framework; we own the host.
  2. Extism — quick plugin surface, but an extra abstraction and a weaker typed boundary for
     streams and multi-value results.
  3. Wasmer / WASI P1 — weaker fit with the Component Model direction.
- Component-model benefits for this project: default-deny capability sandbox (a provider only
  reaches the network through `wasi:http`), language-agnostic guest (Rust, Go, TS, …),
  independently versioned and hot-loadable modules.

## What it means for atomic-router

- Host providers with **`wasmtime` + `wasmtime-wasi`**, typed by a WIT world we define; do not
  add Extism between us and the component model.
- Streaming responses are why WASI 0.3 async matters: chunks cross the boundary as streams,
  not as buffered blobs.
- Provider modules built with `cargo-component`/`wit-bindgen`; note `cargo-component` release
  lag — freeze a known-good toolchain per provider toolchain version.
- Open risks to design around: cold start (instance pooling / prewarming), backpressure across
  the component boundary, and the exact WIT contract (see `spec/open-questions.md`).

## Sources

- <https://wasi.dev/> and <https://wasi.dev/releases/wasi-p3>
- <https://crates.io/crates/wasmtime>, `/wasmtime-wasi`, `/wit-bindgen`, `/cargo-component`, `/extism`
- <https://component-model.bytecodealliance.org/running-components>
