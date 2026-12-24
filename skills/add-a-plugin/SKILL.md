---
name: add-a-plugin
description: Build a wasm provider module for atomic-router and install it with the admin API or MCP; covers the WIT contract, descriptor, settings, install hook and the conformance kit.
---

# Add a plugin to atomic-router

A plugin is a wasm component typed by the WIT package `atomic-router:provider@0.1.0`
(`wit/provider.wit` in the atomic-router repository). It exports `describe`, `install`
and one generic `invoke` (covering every surface) and may call the `host-api` imports
(`get-setting`, `http-fetch`, `ws-connect`, `log`, `now-ms`) plus WASI 0.3 clocks, random
and filesystem with one preopen `/data` (its private data directory). Outbound HTTP/WS
hosts must be listed in the descriptor's `hosts`.

## Build

In Rust, depend on `atomic-router-provider-sdk` (re-exports the `wit-bindgen` bindings),
implement the guest trait and export with `atomic_router_provider_sdk::export!(Component);`.
Build for `wasm32-wasip2`:
`cargo build --release --target wasm32-wasip2 -p <crate>`.
(`cargo component build` does not decode wit-bindgen 0.64 output; plain cargo uses rustc's
bundled wasm-component-ld and produces the same component.)

## Describe

`describe()` returns a descriptor and must work with no settings set and no network:
- `contract = "atomic-router:provider@0.1.0"` exactly (the component-type check is
  authoritative too; a mismatch installs as `incompatible`)
- `models`: `declared_name`, `surface` (`chat|realtime|decision|audio_tts|audio_stt|embedding`),
  `capabilities` (closed set `streaming|tools|vision|reasoning|audio_in|audio_out`), `price`
- `entries`: `kind` (`tool|media`) + manifest (`name`, `description`, `input_schema` JSON
  object, optional `output_schema`, `tags`, `price`)
- `skills`: Agent Skills (`name`, `description`, `files` including `SKILL.md` with `name`
  and `description` frontmatter)
- `settings`: `name`, `kind` (`string|secret|bool|number|url`), `required`, `default`,
  `description`
- `hosts`: exact hostnames or `host:port` entries for `http-fetch` / `ws-connect`

Limits: ≤ 256 models, ≤ 1024 entries, ≤ 64 settings, ≤ 64 hosts, ≤ 16 skills (≤ 32 files,
≤ 128 KiB each). Prices are USD: `{"currency":"USD","rules":[{"measure":"input_tokens",
"rate":1.0,"per":1000000}]}`, with `per > 0`, `rate >= 0`, ≤ 64 rules.

## Payloads

Every `invoke` payload is UTF-8 JSON named by `schema`
(`atomic-router.<surface>.request/v1` / `.response/v1`, `atomic-router.opaque.request/v1`
/ `.response/v1`, or `atomic-router.chat.event/v1` stream items ending with one `finish`
event; realtime is verbatim OpenAI Realtime JSON on the session streams). Usage follows
the token convention: `input_tokens` is uncached input, `cached_input_tokens` cached
input, `output_tokens` includes reasoning; decision, audio, tool/media and realtime use
`measures` (`requests`, `seconds`, `calls`). Report the usage the surface requires.

## Install and configure

Install the module with the admin API (bearer token) or the MCP `admin_plugins_install`
tool:
- `POST /api/v1/admin/plugins` with `{"source": "github:<org>/<repo>:<tag>:<asset>"}`
  (GitHub release asset at
  `https://github.com/<org>/<repo>/releases/download/<tag>/<asset>`) or
  `{"source": "/absolute/path/module.wasm"}`, optionally with
  `"settings": {<name>: <string>}`.
- Set secrets and other values with `admin_settings_set` (REST
  `PUT /api/v1/admin/settings/{plugin_id}/{name}`, MCP tool, or `"settings"` at install);
  a change hot-swaps for the next invocation.
- `install()` runs once after the catalog is written, bounded by `install_ms`; a failure
  rolls the install back with `install_failed` (`stage: install`). A missing, unreadable,
  oversized or non-wasm local `/absolute/path/module.wasm` is a `400 invalid_request`
  (`details.field = "source"`) and leaves no `plugins/<slug>` directory or catalog rows
  (D136).
- `admin_plugins_refresh` re-describes the plugin; `admin_plugins_remove` deletes it
  (record, catalog rows, module and data directory); `admin_plugins_get` shows the record
  (`status`, `contract`, `hosts`, `sha256`) and descriptor.

## Test before shipping

`crates/test-plugin` (`atomic-router-test-plugin`) is the reference module and test
double. Run the provider conformance kit against a built module:
`cargo run -p atomic-router-conformance -- <plugin.wasm>` (also
`cargo test -p atomic-router-conformance` for the test plugin).

## Ship it in this repository

Before opening a PR, wire the new guest crate into every duplicated repository list:

- Add it to `[workspace] members` in the root `Cargo.toml`, add its row to `ALLOWED` in
  `crates/atomic-router/tests/workspace_deps.rs`, and update that file's member-count
  assertion.
- Add its package to every host-command `--exclude` list and to `EXCLUDES` in
  `.github/workflows/ci.yml`. Add the wasm build (and any host unit-test command) to the
  verification sequences in `CONTRIBUTING.md`, `AGENTS.md`, `spec/implementation-plan.md`
  and CI.
- Add the wasm build and upload path to `.github/workflows/release.yml`; otherwise CI can
  pass while tagged releases omit the plugin.
- Update the plugin table in `README.md`, the workspace layout and dependency tables in
  `spec/implementation-plan.md`, the relevant workspace counts, and
  `docs/keys-needed.md`; append an ADR to `docs/decisions.md`.
- Build and run the conformance kit, then install and exercise the module live through the
  admin API or MCP.
