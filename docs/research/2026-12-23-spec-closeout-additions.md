# Spec close-out additions — crates and toolchain for review #2

*2026-12-23*

## Question

The round-2 review (2026-12-23) named stack gaps: the admin-token RNG source, the logging
subscriber, the pinned Rust toolchain, dev-dependencies, and the `axum` feature needed for
multipart uploads (NT-14, D94).

## Findings

- **crates.io `max_stable_version`, checked 2026-12-23** via the crates.io API
  (`https://crates.io/api/v1/crates/<name>`): `getrandom` 0.4.4, `tracing-subscriber`
  0.3.24, `tempfile` 3.27.0.
- **Local toolchain:** `rustc 1.100.1 (20ddd0171 2026-11-25)` installed on the development
  machine; `rust-toolchain.toml` pins `channel = "1.100.1"`.
- `axum` 0.8.9 needs the `ws` **and** `multipart` features (`/v1/audio/transcriptions` is
  `multipart/form-data`); `tokio-tungstenite` 0.30.0, `reqwest` 0.13.5 and `tempfile` 3.27.0
  serve as dev-dependencies/test clients.

## What it means for atomic-router

Pin `getrandom` 0.4.4 (admin token: 32 random bytes, hex), `tracing-subscriber` 0.3.24
(logging), `tempfile` 3.27.0 (dev), `axum` with `ws` + `multipart`, and toolchain `1.100.1`
in `rust-toolchain.toml`; listed in `docs/architecture.md` §14 and `spec/L4-tech.md`.

## Sources

- <https://crates.io/api/v1/crates/getrandom>, `/tracing-subscriber`, `/tempfile` (2026-12-23)
- `rustc --version` on the development machine (2026-12-23)
