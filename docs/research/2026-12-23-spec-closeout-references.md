# Spec close-out references — crate versions, MCP revision, decisions API

*2026-12-23*

## Question

The EGM review (2026-12-22) demanded exact stack versions, named crates for MCP, WebSocket and
SQLite, the MCP protocol revision, and a concrete TypeSafe/System One decision shape before
the spec could be called implementation-ready (BL-3, MJ-14, MJ-20).

## Findings

- **crates.io `max_stable_version`, checked 2026-12-23** via the crates.io API
  (`https://crates.io/api/v1/crates/<name>`):
  `wasmtime` 52.0.0, `wasmtime-wasi` 52.0.0, `wasmtime-wasi-http` 52.0.0, `wit-bindgen` 0.64.1,
  `cargo-component` 0.21.1, `switchyard-protocol` 0.5.0, `switchyard-translation` 0.5.0,
  `switchyard-libsy` 0.5.0, `axum` 0.8.9, `tokio` 1.55.0, `tokio-tungstenite` 0.30.0,
  `rmcp` 3.17.0, `rusqlite` 0.44.0, `reqwest` 0.13.5, `serde` 1.0.230, `serde_json` 1.0.157,
  `uuid` 1.29.3, `sha2` 0.11.3, `base64` 0.23.1, `thiserror` 2.0.21, `anyhow` 1.0.105,
  `tracing` 0.1.45, `clap` 4.6.10, `schemars` 1.2.3.
- **MCP revision: 2026-07-28.** The July 2026 revision makes MCP stateless at the transport
  layer: protocol version and client capabilities travel with each request, `server/discover`
  replaces the capability handshake, and Streamable HTTP requires `Mcp-Method` / `Mcp-Name`
  headers. The official Rust SDK `rmcp` 3.x supports it (3.17.0 is current); earlier
  revisions (2025-06-18, 2025-11-25) stay backwards-compatible on the wire.
- **Skills extension: SEP-2640, `io.modelcontextprotocol/skills`** — Final; serves Agent
  Skills (`SKILL.md` directories) over the existing MCP `resources` primitive via
  `skills/list`, `skills/get` and `resources/read` on `skill://` URIs; extensions became
  first-class in the 2026-07-28 revision.
- **Decision models (aimlapi System One)** — from
  [aimlapi-surface-map](./2026-12-21-aimlapi-surface-map.md) (no new fetch): `state` (JSON
  object) + `questions` → an answer with `type: "choice"`, `choice` (an option key),
  `confidence` (0–1) and `probabilities`. The router exposes this as `POST /v1/decisions`
  and never routes with it (D17).

## What it means for atomic-router

- Pin the exact versions above in the workspace `Cargo.toml` and `Cargo.lock` (D75); status
  vocabulary `decided` / `tentative` / `open` in every doc.
- The MCP plane targets revision **2026-07-28** through `rmcp` 3.17.0 on `/mcp`, stateless
  Streamable HTTP (D75, spec/data-shapes.md).
- `search_tool` stays FTS5-only in v1 (D70); the decision surface shape is the one in
  spec/provider-contract.md.

## Sources

- <https://crates.io/api/v1/crates/> (each crate URL, 2026-12-23)
- <https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http>
- <https://github.com/modelcontextprotocol/rust-sdk> (rmcp 3.x, MCP 2026-07-28 support)
- <https://modelcontextprotocol.io/seps/2640-skills-extension>
- <https://modelcontextprotocol.io/extensions/skills/overview>
