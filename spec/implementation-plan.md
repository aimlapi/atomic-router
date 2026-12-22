# Implementation plan — workspace, phases, verification

How v1 gets built (D78, D94). No code exists yet; this is the exact boundary an implementer
can start from. After P0 the commands below exist and run.

## Workspace layout

Cargo workspace at the repo root. Packages are named `atomic-router-<name>`; directories are
`crates/<name>` (so `crates/test-plugin` is package `atomic-router-test-plugin`).
Workspace members: the 16 crates below; resolver = 3; edition 2024; exact `=x.y.z` pins
(D75); `Cargo.lock` committed.

| crate dir | package | owns | component |
| --- | --- | --- | --- |
| `crates/atomic-router` | `atomic-router` | binary `atomic-router`; bootstrap: parse `--config`, load config, open store, build components, bind three listeners, boot default plugins, run | composition root |
| `crates/config` | `atomic-router-config` | boot config schema (`config/default.toml` embedded), first-boot write, path resolution, bootstrap order | `config` |
| `crates/store` | `atomic-router-store` | SQLite connection, migrations (`migrations/0001_init.sql`), typed queries, all writes | `store` |
| `crates/telemetry` | `atomic-router-telemetry` | request/attempt records, bounded channel + writer task, drop counter, cost computation (D62), retention prune | `telemetry` |
| `crates/catalog` | `atomic-router-catalog` | descriptor ingestion, catalog snapshot, aliases, FTS5 index + `search_tool`, refresh (admin + lazy), `sort_price` writes | `catalog` |
| `crates/routing` | `atomic-router-routing` | `plan(surface, model_name)` → ordered chain with aliases + `sort_price`; pure policy | `routing` |
| `crates/translation` | `atomic-router-translation` | Switchyard adapter: decode/encode the 3 chat wire formats, decisions, audio, embeddings; normalized JSON payloads; `extensions`; error mapping; tool-call extraction/injection; catalog tool merge | `translation` |
| `crates/provider-host` | `atomic-router-provider-host` | Wasmtime engine, WIT bindings (`wit/provider.wit`), instance pool, `describe`/`install`/`invoke`, streams, realtime sessions, host imports (settings snapshot, `http-fetch` allowlist, WS, log, clock), budgets, deadlines, cancellation | `provider_host` |
| `crates/ingress` | `atomic-router-ingress` | data-plane axum router (route table D76), wire-format detection, attempt loop + commit point (D56), tool-resolution loop (D61/D88/D90), SSE/WS encoding, request id, error encoding, realtime WebSocket | `ingress` |
| `crates/mcp` | `atomic-router-mcp` | `rmcp` 3.x Streamable HTTP server at `/mcp`: tools/list, tools/call, `search_tool`, admin tools (from `control`), skills, `instructions` | `mcp` |
| `crates/control` | `atomic-router-control` | the 19 admin operations as annotated functions, axum admin router, REST bearer token check | `control` |
| `crates/control-macros` | `atomic-router-control-macros` | `#[admin_op]` proc-macro: REST route + MCP tool schema from one function | `control` |
| `crates/shared` | `atomic-router-shared` | `RouterError` + envelopes, surface/wire-format/kind enums, ids (UUIDv7), `price`/`sort_price`, naming/slug normalization | cross-cutting |
| `crates/provider-sdk` | `atomic-router-provider-sdk` | guest-side re-export of the `wit-bindgen` bindings for plugin authors | guest SDK |
| `crates/conformance` | `atomic-router-conformance` | provider conformance kit: runs the contract matrix against any `.wasm` plugin | tests |
| `crates/test-plugin` | `atomic-router-test-plugin` | a small Rust wasm provider module used by integration tests (behavior matrix below) | test double |

### File manifest (repository-relative, exact)

Every file below exists by the end of the phase named in the allowlist; no other source
file is created in its crate.

```
Cargo.toml  Cargo.lock  rust-toolchain.toml  .gitignore  AGENTS.md  README.md
wit/provider.wit
config/default.toml
skills/atomic-router/SKILL.md
skills/add-a-plugin/SKILL.md

crates/atomic-router/Cargo.toml
crates/atomic-router/src/main.rs
crates/atomic-router/src/lib.rs
crates/atomic-router/tests/harness.rs
crates/atomic-router/tests/p0_boot.rs
crates/atomic-router/tests/p1_install.rs
crates/atomic-router/tests/p2_chat.rs
crates/atomic-router/tests/p3_tools.rs
crates/atomic-router/tests/p4_mcp_admin.rs
crates/atomic-router/tests/p5_surfaces.rs
crates/atomic-router/tests/p6_lifecycle.rs
crates/atomic-router/tests/workspace_deps.rs

crates/config/Cargo.toml      crates/config/src/lib.rs
crates/config/src/schema.rs   crates/config/src/bootstrap.rs

crates/store/Cargo.toml       crates/store/src/lib.rs
crates/store/src/db.rs        crates/store/src/rows.rs
crates/store/src/plugins.rs   crates/store/src/settings.rs
crates/store/src/catalog.rs   crates/store/src/aliases.rs
crates/store/src/records.rs   crates/store/migrations/0001_init.sql

crates/telemetry/Cargo.toml   crates/telemetry/src/lib.rs
crates/telemetry/src/cost.rs  crates/telemetry/src/writer.rs
crates/telemetry/src/prune.rs

crates/catalog/Cargo.toml     crates/catalog/src/lib.rs
crates/catalog/src/snapshot.rs crates/catalog/src/ingest.rs
crates/catalog/src/search.rs  crates/catalog/src/refresh.rs

crates/routing/Cargo.toml     crates/routing/src/lib.rs

crates/translation/Cargo.toml crates/translation/src/lib.rs
crates/translation/src/chat.rs crates/translation/src/decisions.rs
crates/translation/src/audio.rs crates/translation/src/embedding.rs
crates/translation/src/tools.rs crates/translation/src/extensions.rs
crates/translation/src/errors.rs

crates/provider-host/Cargo.toml crates/provider-host/src/lib.rs
crates/provider-host/src/engine.rs crates/provider-host/src/bindings.rs
crates/provider-host/src/pool.rs crates/provider-host/src/invoke.rs
crates/provider-host/src/realtime.rs crates/provider-host/src/host_api.rs

crates/ingress/Cargo.toml     crates/ingress/src/lib.rs
crates/ingress/src/routes.rs  crates/ingress/src/chat.rs
crates/ingress/src/surfaces.rs crates/ingress/src/realtime.rs
crates/ingress/src/attempts.rs crates/ingress/src/tool_loop.rs
crates/ingress/src/models.rs  crates/ingress/src/errors.rs

crates/mcp/Cargo.toml         crates/mcp/src/lib.rs
crates/mcp/src/server.rs      crates/mcp/src/tools.rs
crates/mcp/src/skills.rs

crates/control/Cargo.toml     crates/control/src/lib.rs
crates/control/src/auth.rs    crates/control/src/router.rs
crates/control/src/plugins.rs crates/control/src/settings.rs
crates/control/src/aliases.rs crates/control/src/models.rs
crates/control/src/tools.rs   crates/control/src/records.rs

crates/control-macros/Cargo.toml  crates/control-macros/src/lib.rs

crates/shared/Cargo.toml      crates/shared/src/lib.rs
crates/shared/src/error.rs    crates/shared/src/surface.rs
crates/shared/src/price.rs    crates/shared/src/naming.rs

crates/provider-sdk/Cargo.toml  crates/provider-sdk/src/lib.rs

crates/conformance/Cargo.toml crates/conformance/src/lib.rs
crates/conformance/src/main.rs crates/conformance/src/matrix.rs
crates/conformance/tests/run_test_plugin.rs
crates/conformance/fixtures/chat_openai/{request_tool_call,response_tool_call,stream_text_and_tool_delta,stream_error}.json
crates/conformance/fixtures/chat_responses/{request_tool_call,response_tool_call,stream_text_and_tool_delta,stream_error}.json
crates/conformance/fixtures/anthropic_messages/{request_tool_call,response_tool_call,stream_text_and_tool_delta,stream_error}.json
crates/conformance/fixtures/wasm/incompatible.wasm
crates/test-plugin/Cargo.toml  crates/test-plugin/src/lib.rs
```

`AGENTS.md` gains the Commands block once P0 lands; `Cargo.lock` is committed;
`.gitignore` ignores `/target`.

### Allowed internal dependencies

No edge outside this table (enforced by `crates/atomic-router/tests/workspace_deps.rs` via
`cargo metadata`); external dependencies follow the exact pins (D75, D94):

| crate | may depend on (internal) |
| --- | --- |
| `shared` | — |
| `config` | `shared` |
| `store` | `shared` |
| `provider-host` | `shared` |
| `telemetry` | `shared`, `store` |
| `catalog` | `shared`, `store`, `provider-host` |
| `routing` | `shared`, `catalog` |
| `translation` | `shared` |
| `control-macros` | — |
| `control` | `shared`, `store`, `catalog`, `provider-host`, `control-macros` |
| `ingress` | `shared`, `translation`, `routing`, `catalog`, `provider-host`, `telemetry` |
| `mcp` | `shared`, `catalog`, `provider-host`, `control`, `telemetry` |
| `provider-sdk` | — |
| `conformance` | `shared`, `provider-host` |
| `test-plugin` | `provider-sdk` |
| `atomic-router` | every workspace crate except `conformance`, `test-plugin` |

## Phases — write allowlist

Each phase creates/modifies only the files listed for it (plus its `Cargo.toml` when a
dependency changes) and leaves the workspace building and `cargo test --workspace` green.

| phase | files created or modified | checkpoint |
| --- | --- | --- |
| **P0 skeleton** | root `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `.gitignore`, `AGENTS.md`; `crates/shared/**` (all six files); `crates/config/**`; `crates/store/**` (incl. `migrations/0001_init.sql`); `crates/atomic-router/{Cargo.toml,src/main.rs,src/lib.rs,tests/harness.rs,tests/p0_boot.rs}`; stubs `crates/ingress/src/lib.rs`, `crates/mcp/src/lib.rs`, `crates/control/src/lib.rs` (404/405 routers) | `cargo check --workspace --all-targets`; `p0_*` tests green |
| **P1 provider host + install** | `wit/provider.wit`, `config/default.toml`, `crates/provider-sdk/**`, `crates/provider-host/**` (engine, bindings, pool, invoke, host_api, lib), `crates/test-plugin/**`, `crates/control-macros/**`, `crates/control/{auth.rs,router.rs,plugins.rs}`, `crates/catalog/{snapshot.rs,ingest.rs,lib.rs}`, `crates/shared/{error.rs,naming.rs}`, `crates/store/{plugins.rs,settings.rs}`, `crates/atomic-router/tests/p1_install.rs` | install the test plugin; models/entries/settings in DB and `admin_plugins_get` |
| **P2 chat vertical** | `crates/translation/{lib.rs,chat.rs,errors.rs,extensions.rs,tools.rs}`, `crates/routing/**`, `crates/ingress/{lib.rs,routes.rs,chat.rs,attempts.rs,errors.rs,models.rs}`, `crates/telemetry/{lib.rs,cost.rs,writer.rs}`, `crates/provider-host/src/invoke.rs`, `crates/atomic-router/tests/p2_chat.rs` | a chat stream through `test-plugin`, failover across two local plugins, request + attempt rows |
| **P3 three chat formats + tool resolution** | `crates/translation/{chat.rs,tools.rs,extensions.rs}`, `crates/ingress/{tool_loop.rs,routes.rs}`, `crates/conformance/fixtures/{chat_openai,chat_responses,anthropic_messages}/*.json`, `crates/atomic-router/tests/p3_tools.rs` | tool loop with the test plugin's tool; golden stream fixtures |
| **P4 MCP + admin** | `crates/mcp/**`, `crates/control/**` (all ops, `router.rs`, `auth.rs`), `crates/control-macros/src/lib.rs`, `crates/catalog/{search.rs,refresh.rs,lib.rs}`, `crates/atomic-router/tests/{p4_mcp_admin.rs,workspace_deps.rs}` | an MCP client calls a tool, searches, installs a plugin, edits a price; REST/MCP parity; allowlist test |
| **P5 remaining surfaces** | `crates/translation/{decisions.rs,audio.rs,embedding.rs}`, `crates/ingress/{surfaces.rs,realtime.rs}`, `crates/provider-host/src/realtime.rs`, `crates/atomic-router/tests/p5_surfaces.rs` | one request per surface; realtime open/close/rejects with the test plugin |
| **P6 skills + lifecycle polish** | `skills/atomic-router/SKILL.md`, `skills/add-a-plugin/SKILL.md`, `crates/mcp/{skills.rs,lib.rs}`, `crates/telemetry/src/prune.rs`, `crates/conformance/**` (kit + fixtures + `wasm/incompatible.wasm`), `crates/atomic-router/src/lib.rs` (boot defaults), `crates/atomic-router/tests/p6_lifecycle.rs` | full suite + conformance against `test-plugin` |

## Test doubles and harness

**`crates/test-plugin` (`atomic-router-test-plugin`).** A component exporting
`describe`/`install`/`invoke`. Descriptor: models `test-chat` (chat; capabilities
`streaming`, `tools`), `test-embed` (embedding), `test-decide` (decision), `test-tts`
(audio_tts), `test-stt` (audio_stt), `test-realtime` (realtime); entries tool `echo`
(tags `echo`, `test`, `input_schema` `{"type":"object"}`, price `calls` 0.01) and media
`image`; skill `test-skill`; hosts `["127.0.0.1"]`; settings: `upstream_url` (url, default
`http://127.0.0.1:18080`), `api_key` (secret, required, no default), `behavior` (string,
default `ok`), `tool_name` (string, default `""`). `describe()` needs no settings and no
network. `install()` calls `GET {upstream_url}/install` via `http-fetch` and fails on a
non-200. `invoke` forwards the normalized envelope to `POST {upstream_url}/{surface}` and
returns the fake upstream's response; `behavior` overrides: `ok` (normal), `error`
(`provider-error{status:500,code:"upstream_error"}`), `timeout` (blocks until cancelled;
tests set `first_event_ms = 100`), `trap` (`unreachable!()`), `bad_payload` (invalid
envelope bytes), `stream_error` (one `text_delta` then `finish` with error), `tool_call`
(one `tool_call` named by `tool_name`).

**Fake upstream** (an axum server in the integration test binary, bound once to
`127.0.0.1:18080`, shared across tests; a control handle sets responses): `GET /install` →
200 `{}` (500 toggles hook failure); `POST /chat`, `/tool`, `/embed`, `/decide`, `/tts`,
`/stt` → a canned `atomic-router.<surface>.response/v1` JSON (or chat event stream) and
record the received payload for assertions; `/realtime` accepts the module's WS.

**Harness contract** (`crates/atomic-router/tests/harness.rs`): creates a temp managed dir
(`tempfile`), writes `config.toml` with `port = 0` for all three listeners, temp
`database.path`, and per-test timeout overrides; spawns
`target/debug/atomic-router --config <path>`; reads stderr until the line
`listening data=<addr> mcp=<addr> admin=<addr>` appears (timeout 10 s) and parses the three
addresses; reads `admin.token` from the managed dir; kills the child on drop. The test
plugin wasm path is `ATOMIC_ROUTER_TEST_PLUGIN` if set, else
`target/wasm32-wasip2/release/atomic_router_test_plugin.wasm`; if absent the test fails
with the build command.

**Fixture format** (`crates/conformance/fixtures/<wire_format>/<case>.json`, one JSON
document per case; `<wire_format>` ∈ `chat_openai`, `chat_responses`,
`anthropic_messages`): request case `{"client_request": {…}, "normalized_request": {…}}`;
response case `{"provider_response": {…}, "client_response": {…}}`; stream case
`{"provider_events": [chat.event/v1…], "client_sse": "<exact bytes>"}`. File names:
`request_<case>.json`, `response_<case>.json`, `stream_<case>.json` (cases above).
`fixtures/wasm/incompatible.wasm` is the test-plugin source built with `contract =
"atomic-router:provider@0.2.0"`, committed for the incompatible-install test.

## Test plan — named cases

**P0** `p0_boot_first_run` (first boot writes config, DB at `user_version` 1, token 64 hex
mode 0600, readiness line; 404/405 envelopes); `p0_config_unknown_key_rejected` (`[refresh]`
→ exit non-zero naming the key); `p0_config_paths_bootstrap` (`~` expansion, relative DB
path, `--config` absent file writes default, port 0 binds); `p0_store_migrations_cascade`
(migration idempotent; children cascade on `plugin_key` delete).

**P1** `p1_install_local_test_plugin` (row active, `described_at` set, catalog rows and
settings descriptors present); `p1_install_incompatible_record` (fixture wasm → Plugin
`status = incompatible`, contract string, no catalog rows; reinstall same key replaces it);
`p1_install_hook_failure_rolls_back` (`/install` 500 → 502 `install_failed` stage
`install`, nothing persisted); `p1_install_update_keeps_state` (new tag same key: id
changes, settings value, operator price and data dir survive); `p1_remove_deletes_all`;
`p1_descriptor_validation` (unit table: every D84 rule → `invalid_descriptor` /
`invalid_skill`).

**P2** `p2_chat_stream_openai` (SSE deltas, `X-Request-Id`, one request + one attempt row
with cost); `p2_failover_before_commit` (first `error`, second `ok`: two attempts, second
answers); `p2_post_commit_error` (`stream_error`: error event, no failover);
`p2_attempt_timeout` (`timeout` → `timeout` 504, failover if next target exists);
`p2_missing_setting` (no `api_key` → 400 `configuration_error` details); `p2_unknown_model`
(404 + header, one lazy refresh retried); `p2_total_deadline` (config `total_ms` short →
504 `timeout` deadline `total_ms`).

**P3** `p3_golden_chat_formats` (all fixture request/response/stream cases); `p3_extensions`
(same-format round trip keeps top-level unknown, cross-format drops it, nested dropped);
`p3_catalog_tools_merged` (client `tools: []` → upstream sees catalog entries in `mcp_name`
order; client-declared same name not replaced); `p3_tool_loop_two_rounds` (model tool call
→ tool attempt via `surface = tool`, `entry = manifest.name`, full opaque envelope;
tool-call events suppressed; `tool_rounds = 1`); `p3_tool_loop_client_shadow`;
`p3_tool_loop_limit_five`; `p3_tool_error_result` (`is_error` result fed back);
`p3_media_entry_uses_media_ms`.

**P4** `p4_admin_rest_auth` (no/wrong token 401, token ok); `p4_admin_all_ops_parity` (all
19 over REST and as MCP admin tools, same JSON, no token on MCP); `p4_mcp_pagination_order`
(unit with synthetic entries: sorted by name, page 100, cursor stable); `p4_price_edit`
(set operator price → survives refresh → reset restores plugin price; `sort_price`
recomputed); `p4_search_tool_fts` (mapping, phrase quoting, empty query, limit clamp,
`name = mcp_name`, bm25 ascending); `p4_aliases` (alias renames, canonical list, bad
target 400, shadow legal); `p4_records_filters` (limit/before/model/kind/status, get with
attempts); `p4_settings_hot_swap` (in-flight snapshot kept, next invocation sees new
value); `p4_admin_errors` (details shapes for 404/400/409); `p4_workspace_dependency_allowlist`.

**P5** `p5_decisions_route` (answers; no model 400; wrong-surface name 404);
`p5_embeddings_route`; `p5_audio_routes` (speech bytes content type; multipart
transcription); `p5_realtime_session` (101, event relay, request + attempt row with
`seconds` measure and cost, close 1000); `p5_realtime_rejects` (missing model 400, unknown
404, 17th session 503 `overloaded`); `p5_realtime_precommit_failure` (server error event +
close 1011); `p5_realtime_usage` (`response.done` usage summed to tokens).

**P6** `p6_bundled_skills` (list/get by URI, `resources/read`, plugin skill by slug);
`p6_boot_default_plugin` (unit with fake fetcher: missing key installed, present key
skipped, failure warns and boot continues); `p6_retention_prune` (old requests removed,
attempts cascade, 0 keeps); `p6_telemetry_drop` (full queue increments drop counter and
logs WARN); `p6_conformance_against_test_plugin` (the kit passes).

**Provider conformance kit** (`atomic-router-conformance`): given a `.wasm`, checks the
contract predicate, descriptor validation, `describe`, `install`, a chat stream, an opaque
tool call, an error return, and that it stays within budgets.

**Golden fixtures** are compared in `p3_golden_chat_formats` and by the kit.

## Verification commands (planned; they run from P0 on)

Run in this order — the integration tests and conformance read the built test-plugin wasm:

```sh
cargo fmt --check
cargo clippy --workspace -- -D warnings
cargo check --workspace --all-targets
cargo component build --release -p atomic-router-test-plugin   # → target/wasm32-wasip2/release/atomic_router_test_plugin.wasm
cargo test --workspace
cargo test -p atomic-router-conformance
```

`ATOMIC_ROUTER_TEST_PLUGIN` overrides the wasm path for the integration tests.
