# Implementation plan — workspace, phases, verification

How v1 gets built (D78). No code exists yet; this is the boundary an implementer can start
from. After P0 the commands below exist and run.

## Workspace layout

Cargo workspace at the repo root. Packages are named `atomic-router-<name>`; directories are
`crates/<name>`.

| crate | owns | component |
| --- | --- | --- |
| `atomic-router` | binary `atomic-router`; bootstrap: parse `--config`, load config, open store, build components, bind three listeners, boot default plugins, run | composition root |
| `config` | boot config schema (`config/default.toml` embedded via `include_str!`), first-boot write, path resolution | `config` |
| `store` | SQLite connection, migrations (`migrations/0001_init.sql`), typed queries, all writes | `store` |
| `telemetry` | request/attempt records, bounded channel + writer task, cost computation (D62), retention prune | `telemetry` |
| `catalog` | descriptor ingestion, catalog snapshot (models, entries, skills, settings descriptors), aliases application, FTS5 index + `search_tool`, refresh (admin + lazy) | `catalog` |
| `routing` | `plan(model_name)` → ordered chain with aliases + `sort_price`; pure policy | `routing` |
| `translation` | Switchyard adapter: decode/encode the 3 chat wire formats, decisions, audio, embeddings; normalized JSON payloads; `extensions`; error mapping; tool-call extraction/injection | `translation` |
| `provider-host` | Wasmtime engine, WIT bindings (`wit/provider.wit`), instance pool, `describe`/`install`/`invoke`, streams, realtime session handle, host imports (settings snapshot, HTTP allowlist, WS, log, clock), budgets, deadlines, cancellation | `provider_host` |
| `ingress` | data-plane axum router (route table D76), wire-format detection, attempt loop + commit point (D56), tool-resolution loop (D61), SSE/WS encoding, request id, error encoding, realtime WebSocket | `ingress` |
| `mcp` | `rmcp` 3.x Streamable HTTP server at `/mcp`: tools/list, tools/call, `search_tool`, admin tools (registered by `control`), skills (`skills/list`, `skills/get`, `resources/read`), `instructions` | `mcp` |
| `control` | the 19 admin operations as annotated functions, axum admin router, admin bearer token check | `control` |
| `control-macros` | `#[admin_op]` proc-macro: REST route + MCP tool schema from one function | `control` |
| `shared` | `RouterError` + envelopes, surface/wire-format enums, ids (UUIDv7), time | cross-cutting |
| `provider-sdk` | guest-side re-export of the `wit-bindgen` generated bindings for plugin authors | guest SDK |
| `conformance` | provider conformance kit: runs the contract matrix against any `.wasm` plugin | tests |

Other root files:

```
Cargo.toml                    workspace + exact pins (D75)
rust-toolchain.toml           pinned stable toolchain
wit/provider.wit              the WIT world (spec/provider-contract.md)
config/default.toml           default boot config (D71)
skills/atomic-router/SKILL.md bundled skill 1 (D65)
skills/add-a-plugin/SKILL.md  bundled skill 2 (D65)
crates/store/migrations/0001_init.sql   DDL (spec/data-shapes.md)
crates/test-plugin/           a small Rust wasm provider module (package test-plugin) used by integration tests
crates/conformance/fixtures/  golden streams per chat wire format
crates/atomic-router/tests/   integration tests booting the binary in a temp managed dir
```

## Phases (each leaves the workspace building and `cargo test` green)

| phase | delivers | checkpoint |
| --- | --- | --- |
| **P0 skeleton** | workspace, `shared`, `config` + `default.toml`, `store` + migration 0001, binary boots, opens DB, writes config/token on first boot, binds the three listeners (404/405 routes) | `cargo check --workspace --all-targets`, config + store tests |
| **P1 provider host + install** | `wit/provider.wit`, `provider-host`, `provider-sdk`, `test-plugin`, `control` bootstrap ops (`plugins_install` local path, `plugins_list/get/remove/refresh`), descriptor → `catalog` rows, `store` writers | install the test plugin; its models/entries appear in DB and `admin_models_list` |
| **P2 chat vertical** | `translation` (OpenAI Chat Completions), `routing.plan`, `ingress` attempt loop + commit point, `telemetry` records + cost, error envelopes, `GET /v1/models` (OpenAI shape), settings snapshot | a chat stream through a real provider plugin, failover across two plugins, one `requests` row + attempts |
| **P3 three chat formats + tool resolution** | OpenAI Responses, Anthropic Messages, Anthropic `/v1/models` shape, tool-resolution loop (D61), `extensions` round-trip | tool-call loop test with the test plugin's tool; golden stream fixtures |
| **P4 MCP + admin** | `mcp` (`rmcp`, tools/list, tools/call, `search_tool` FTS5, skills listing), `control` full 19 ops + `#[admin_op]`, `mcp` admin tools, aliases, prices edit/reset, records list/get, lazy refresh, `settings` hot-swap | an MCP client calls a tool, searches, installs a plugin and edits a price; admin REST parity |
| **P5 remaining surfaces** | decisions, audio TTS/STT, embeddings, realtime sessions (module-side adaptation, D58), realtime close codes/idle/max | one request per surface; realtime echo test with the test plugin |
| **P6 skills + lifecycle polish** | bundled skills + `instructions`, provider skills over MCP, boot default plugins (GitHub fetch), retention prune, conformance kit + fixtures, refresh retry | full suite + conformance against `test-plugin` |

## Test plan

1. **Unit tests per crate**: config defaults/parse; store migrations + CRUD; `routing` chain
   order (`sort_price`, ties, aliases, shadowing); pricing cost + `sort_price`; name
   normalization and the 64-char hash rule; alias validation; error-envelope mapping per
   wire format; descriptor validation limits; FTS query + bm25 ordering; setting kind
   validation; retention prune.
2. **Integration tests** (`crates/atomic-router/tests/`): boot the binary in a temp managed
   dir with the test plugin wasm and a temp config; exercise every data-plane route, the
   MCP endpoint, and admin REST; assert `X-Request-Id` and request/attempt rows; failover
   (first plugin error → second answers; timeout → next; post-commit error → error event);
   tool loop (2 rounds, limit 5, tool error as result, client-declared shadow); hot-swap
   settings snapshot; realtime session open/close; retention.
3. **Golden fixtures** (`crates/conformance/fixtures/`): normalized request ↔ wire-format
   request for each chat format, normalized event stream ↔ SSE bytes for each chat format,
   including tool-call deltas and error events.
4. **Provider conformance kit** (`atomic-router-conformance`): given a `.wasm`, checks
   contract version, descriptor validity, `describe`, `install`, a chat stream, an opaque
   tool call, an error return, and that it stays within budgets.
5. **End-to-end smoke**: a scripted run with the test plugin and a fake upstream HTTP
   server (`axum` test server implementing the plugin's expected provider API).

## Verification commands (planned; they run from P0 on)

```sh
cargo check --workspace --all-targets
cargo test --workspace
cargo clippy --workspace -- -D warnings
cargo fmt --check
cargo component build --release -p test-plugin       # builds crates/test-plugin → wasm
cargo test -p atomic-router-conformance               # runs the kit against the built wasm
```
