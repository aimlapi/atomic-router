# Guest toolchain — building provider modules with the pinned stack

*2026-12-23*

## Question

The spec pins `cargo-component` 0.21.1 and `wit-bindgen` 0.64.1 for provider modules (D75).
Does `cargo component build` actually build the test plugin against the final WIT world?

## Findings

- **`cargo-component` 0.21.1 cannot decode `wit-bindgen` 0.64.1's encoded world** (last
  `cargo-component` publish was 2025-03-18): it fails with `invalid leading byte 0x43`
  (and `[async]wait-until` with older `wit-bindgen` 0.41). The pinned host/guest stack
  still works — only that build wrapper does not.
- **Plain cargo builds wasm32-wasip2 components**: rustc 1.100.1's `wasm32-wasip2` target
  ships `wasm-component-ld`, so `cargo build --release --target wasm32-wasip2 -p
  atomic-router-test-plugin` produces the same component path
  `target/wasm32-wasip2/release/atomic_router_test_plugin.wasm` with no wrapper.
- **WASI 0.3 imports need WIT files on disk**: `include wasi:clocks/imports@0.3.0`,
  `wasi:random/imports@0.3.0` and `wasi:filesystem/imports@0.3.0` require the three
  packages as `wit/deps/{clocks,random,filesystem}.wit` (copied from `wasmtime-wasi` 52's
  p3 WIT — the pinned runtime version). `crates/test-plugin/Cargo.toml` points its
  component target at them.
- **WIT `async func` is required for `spawn_local`** with `wit-bindgen` 0.64: only a
  WIT-async export gets a task context; `invoke` is therefore `async func` while `describe`
  and `install` stay synchronous.
- **wasmtime 52 lifts guest-returned streams host-readable only**, so a
  `session-handle.inbound` could never be host-written; the host creates the client stream
  and passes it as `invocation.inbound`, and `session-handle` carries `outbound` only.

## What it means for atomic-router

- The guest build command is `cargo build --release --target wasm32-wasip2 -p
  atomic-router-test-plugin` (fixture: add `--features incompatible`), documented in
  `AGENTS.md` and `spec/implementation-plan.md` (D112); `cargo-component` stays pinned but
  is not used.
- The WIT text in `spec/provider-contract.md` is `wit/provider.wit` verbatim (D111).

## Sources

- Phase P1/P2 implementation reports (2026-12-23): `cargo-component` 0.21.1 decode failure,
  `wit-bindgen` 0.64 async-export requirement.
- `wasmtime-wasi` 52.0.0 `p3/wit` (WASI 0.3.0 WIT packages, copied to `wit/deps/`).
- `rustc 1.100.1` `wasm32-wasip2` target with `wasm-component-ld` (local build, 2026-12-23).
