# L4 — Tech and data

Facts the layers above rely on: wire formats, surfaces, storage, versions. Canonical shapes
live in [`data-shapes.md`](./data-shapes.md) and [`provider-contract.md`](./provider-contract.md);
this file is the index. Status: `decided` (an ADR exists) · `tentative` (chosen, not
contentious) · `open` (a ledger row — none in v1).

## Wire formats (via Switchyard)

| Format | Client-facing route | Notes |
| --- | --- | --- |
| OpenAI Chat Completions | `POST /v1/chat/completions` | yes |
| OpenAI Responses | `POST /v1/responses` | yes |
| Anthropic Messages | `POST /v1/messages` | yes |
| Amazon Bedrock Converse | — | supported by `switchyard-translation`, **not routed in v1** (D76) |

Source: `switchyard-translation` 0.5.0 (research [switchyard](../docs/research/2026-12-21-switchyard.md)).
Only `translation` imports Switchyard; the provider boundary is the normalized JSON
(provider-contract.md), not a wire format — except realtime (D58).

## Surfaces and routes (D26, D27, D76)

Surface tokens are `chat`, `realtime`, `decision`, `audio_tts`, `audio_stt`, `embedding`,
`tool`, `media` (WIT spells the two audio variants kebab-case, mapped to snake_case in JSON;
D95).

| Surface | Spec | Route(s) | Exposure |
| --- | --- | --- | --- |
| LLM chat (`chat`) | OpenAI Chat Completions · OpenAI Responses · Anthropic Messages | `POST /v1/chat/completions`, `/v1/responses`, `/v1/messages` | standardized API (Switchyard) |
| Realtime (`realtime`) | **OpenAI Realtime** — the one client-facing protocol; the module adapts Gemini Live / GPT-Live (D42, D44, D58) | `GET /v1/realtime?model=` (WebSocket) | standardized API |
| Decision models (`decision`) | Typesafe Decisions API: `model` + `state` + typed `questions` → `choice`, `confidence`, `probabilities` (D92) | `POST /v1/decisions` | standardized API |
| Audio TTS / STT (`audio_tts`, `audio_stt`) | OpenAI audio spec (complete-only in v1, D85) | `POST /v1/audio/speech`, `/v1/audio/transcriptions` | standardized API |
| Embeddings (`embedding`) | OpenAI embeddings API (a plugin's embedding model) | `POST /v1/embeddings` | standardized API (D36) |
| Media (image, video, music/audio, OCR) (`media`) | none — **opaque**; images also have an OpenAI Images shim over a media entry (`image_generate`; D143) | MCP tools; `POST /v1/images/generations` | `tools/call`: single in → single out (D66); images shim: one media entry, `{created, data:[{url}]}` (D143) |
| Tools (`tool`) | none — **opaque** | MCP tools | manifest + synchronous run (D30, D66) |
| Models listing | OpenAI `/v1/models`; Anthropic shape iff the request carries the `anthropic-version` or `x-api-key` header (presence, any value) | `GET /v1/models` | standardized API (D36, D76, D120) |
| Tool search | `search_tool(query, limit?)` — SQLite FTS5 OR/prefix tokens, stopwords dropped, known-price entries first then `bm25` (D70, D204) | MCP tool | MCP |
| Skills | Agent Skills (`SKILL.md`) over `io.modelcontextprotocol/skills` (SEP-2640): `skills/list`, `skills/get`, `resources/read` (`skill://<owner>/<skill>/<path>`) | — | MCP surface (D41, D47, D65) |
| Router administration | 40 operations: REST `/api/v1/admin/*` + `admin_*` MCP tools (D63, D190; update D247, analytics D251, plugin updates D266, registries D261, OAuth D272; telemetry ops are planned, D255) | — | admin API + MCP |
| Admin UI | embedded SolidJS + Tailwind v4 SPA (`ui/dist`, D131) | `GET /` + non-API `GET` client routes (SPA fallback), `GET /assets/*`, `GET /favicon.svg`, any other committed `ui/dist` file (e.g. `/fonts/*`) by path before `index.html` | admin listener, no auth (D256) |
| Ops endpoints | status, readiness, Prometheus metrics (D136) | `GET /healthz`, `GET /readyz` (all listeners); `GET /metrics` (admin listener) | no auth; aggregate counters only |
| MCP transport | Streamable HTTP, revision 2026-07-28 (stateless headers; `initialize` negotiates 2025-11-25; `GET /mcp` 405 `Allow: POST`), `rmcp` 3.17.0, `http://127.0.0.1:8788/mcp` (`/mcp/` alias), any key or none unless `[mcp] require_token = true` (D211) | — | MCP (D32, D75, D204, D211) |
| System-prompt injection | router instruction prepended as the first system message on every normalized chat request (`[system_prompt]`, D129; the default names the MCP endpoint, the four bundled skills (`atomic-router`, `atomic-router-plugins`, `atomic-router-security`, `add-a-plugin`), plugin skills and `search_tool`) | all three chat routes | chat data plane (`ingress`) |

Standardized models are not exposed as MCP tools in v1 (D74). Server: `atomic-router` with
capabilities `tools`, `resources`, extension `io.modelcontextprotocol/skills`, and the
`instructions` field.

Shipped provider modules: `provider-aimlapi` (D117, D121, D147 — all surfaces plus opaque
entries incl. the `mesh_generate` 3D media entry, D278; dynamic catalog 448 models + 1,348
entries (371 per-model media + 968 tools + 9 generic), D303; hosts `api.aimlapi.com`,
`tools.aimlapi.com`, `files.aimlapi.com`) is
the only provider crate in this repository. The other seven live in the default registry
repo `aimlapi/atomic-router-plugins` v0.2.0 (contract 0.4.0, vendored `sdk/` + `wit/`,
`registry-gen`, `registry.json`, `registry.schema.json`, CI/release; D260–D262, D273,
D302):
`provider-openrouter` (D125, D147 — 625 models across six surfaces + 133 entries, D305),
`provider-fal` (D126, D147 — 1,499 entries: 1,497 per-model media/tool entries + `fal_schema`
+ `fal_request_get` on the fal Queue API; 0 Model rows; hosts `queue.fal.run`, `api.fal.ai`,
`fal.ai`, D304), `provider-monid` (D127, D147 — 5,300 entries (5,292 pinned + 8 static) and 9
`embedding` models plus a bundled `monid` skill on `https://api.monid.ai`; run cost as
`measures.usd`, D306), `provider-hirebase` (D130, D151 —
sixteen static `tool` entries (`hirebase_contacts`, D172) and the bundled `hirebase` skill
on `https://api.hirebase.org`; cost as `measures.usd`), `provider-atomic-mail-agentic` (D273,
D301 — the hosted Atomic Mail MCP's 14 tools as dynamic `mail_*` entries on
`https://mcp.atomicmail.ai/mcp` with host-managed OAuth, `descriptor.oauth`, setting kind
`oauth`; no API key; the API-key `provider-atomic-mail` was removed in v0.6),
`provider-jev` (D150 — TypeSafe System One decision models on `https://api.typesafe.ai`)
and the `provider-jobs` combo (D151 — six `jobs_*` tools and the `jobs` skill over the
`hirebase`, `atomic_mail_agentic` and `jev` dependencies, now the plugins-repo ids (D301);
supersedes the removed D128 plugin and D130's `jobs` skill).

## Shapes (index)

| Shape | Where | Status |
| --- | --- | --- |
| Provider contract (WIT world 0.4.0, descriptor `oauth`, payload envelopes, install hook, settings incl. `oauth`, host API) | [provider-contract.md](./provider-contract.md) | decided (D57, D58, D84, D85, D87, D90, D95, D99, D100, D103–D105, D111, D118, D119, D123, D124, D147, D148, D211, D248, D257, D270, D280) |
| SQLite schema (DDL, migrations 0001–0010) | [data-shapes.md](./data-shapes.md) §1 | decided (D55, D68, D80, D83, D86, D100, D104, D105, D248, D251, D256, D261, D265, D268, D271, D280) |
| Boot config schema (`[registries]`, `[oauth]`, cache keys), timeout scopes + managed directory layout | [data-shapes.md](./data-shapes.md) §2 | decided (D45, D71, D82, D100, D101, D129, D135, D136, D141, D147, D211, D247, D248, D249, D251, D255, D256, D257, D261, D265, D267–D269, D271) |
| Pricing descriptor, cost, `sort_price` | [data-shapes.md](./data-shapes.md) §3 | decided (D53, D62, D85, D86, D105) |
| Error envelope and codes | [data-shapes.md](./data-shapes.md) §4 | decided (D67, D81, D105, D114, D115, D248, D251, D257) |
| Data-plane route table + decisions wire | [data-shapes.md](./data-shapes.md) §5 | decided (D76, D92, D95, D100, D141, D143, D202) |
| Admin operations (40), shapes and path keys (`Plugin.update`, `PluginsUpdates`, `Registry`, registry index schema 1, OAuth shapes) | [data-shapes.md](./data-shapes.md) §6 | decided (D37, D63, D93, D102, D104, D105, D148, D184, D190, D203, D231, D247, D251, D255, D256, D257, D261, D263, D264, D266, D272) |
| Admin UI serving, routes and auth model | [data-shapes.md](./data-shapes.md) §6, [security.md](./security.md), [L3 admin-ui flow](./L3-flows/admin-ui.md) | decided (D131, D132, D252, D256, D257) |
| MCP specifics (revision, tools, search, skills) | [data-shapes.md](./data-shapes.md) §7 | decided (D32, D64, D70, D75, D86, D104, D113, D120, D137, D201, D204, D211, D247, D256, D257) |
| Request records | [data-shapes.md](./data-shapes.md) §8 | decided (D68, D85, D89, D100, D105) |
| Defaults (ports, timeouts, limits, caches, registries, retention) | [data-shapes.md](./data-shapes.md) §9 | decided (D59, D71, D82, D101, D136, D141, D147, D205, D211, D238, D247, D248, D251, D255, D256, D257, D261, D265, D267–D269) |
| Threat model | [security.md](./security.md) | decided (D69, D79, D135, D136, D148, D199, D211, D247, D248, D251, D255, D256, D257, D261, D263–D274, D278) |

## Storage

One local SQLite database (`~/.atomic-router/router.sqlite3`, WAL) holds everything (D20, D24):
plugins, settings, models, entries, skills, aliases, requests, request_attempts, the FTS5
index. `store` is the only module that touches it; `control`, `telemetry` (append-only) and
`catalog` (derived) write through it (D55). Configuration is dynamic — a change hot-swaps,
and an in-flight invocation keeps the settings snapshot it started with (D73). The boot
settings file (TOML at `~/.atomic-router/config.toml`, `--config <path>`, default contents
in `config/default.toml`) is the only configuration file and is read once at start (D33,
D45, D71, D82).

## Stack (D75)

| Piece | Choice | Status |
| --- | --- | --- |
| Deployment shape | local daemon, one developer, one machine | decided (D10) |
| Language | Rust, edition 2024, toolchain 1.100.1 (`rust-toolchain.toml`: `rustfmt`, `clippy` components) | decided (D1, D75, D94, D106, D107) |
| Async runtime | `tokio` 1.55.0 | decided (D75) |
| HTTP server | `axum` 0.8.9 (`ws`, `multipart`), `tokio-tungstenite` 0.30.0 | decided (D75, D106) |
| HTTP client | `reqwest` 0.13.5 (rustls) | decided (D75) |
| MCP server | `rmcp` 3.17.0 (MCP 2026-07-28) | decided (D32, D75) |
| Database | `rusqlite` 0.44.0 (`bundled`), WAL | decided (D24, D75) |
| Wasm host | `wasmtime` 52.0.0 + `wasmtime-wasi` 52.0.0 (WASI 0.3 async) | decided (D3, D75) |
| Wasm tooling | `wit-bindgen` 0.64.1; guest builds with `cargo build --release --target wasm32-wasip2` (rustc's `wasm-component-ld`); `cargo-component` 0.21.1 pinned but cannot decode `wit-bindgen` 0.64.1's world | decided (D3, D75, D112) |
| Wasm boundary | WIT `atomic-router:provider@0.4.0` (`sync`, `dependencies`, `catalog-ttl-s`, `call-plugin`, `timeout-ms`); JSON payload envelopes; realtime OpenAI Realtime JSON exception | decided (D57, D58, D84, D85, D90, D95, D100, D105, D147, D148, D248, D257) |
| API formats | `switchyard-protocol` 0.5.0, `switchyard-translation` 0.5.0 | decided (D2, D75) |
| Serialization | `serde` 1.0.230, `serde_json` 1.0.157 | decided (D75) |
| IDs / hashing / RNG | `uuid` 1.29.3 (v7), `sha2` 0.11.3, `base64` 0.23.1, `getrandom` 0.4.4 | decided (D75, D106) |
| OAuth / URL helpers | `open` 5.4.5 (default browser launch; `ATOMIC_ROUTER_NO_BROWSER=1`), `url` 2.5.9, `semver` (version gates, already used by `update`) | decided (D265, D271) |
| Errors / logs / args / schemas | `thiserror` 2.0.21, `anyhow` 1.0.105, `tracing` 0.1.45, `tracing-subscriber` 0.3.24, `clap` 4.6.10, `schemars` 1.2.3 | decided (D75, D106) |
| Dev dependencies | `tempfile` 3.27.0; `reqwest`, `tokio-tungstenite` as test clients | decided (D94, D106) |
| Tool search | SQLite FTS5 / `bm25`, in-database | decided (D70, D104) |
| Admin UI | SolidJS 1.9.21, `@solidjs/router` 0.16.3, Vite 8.4.4, TypeScript 7.1.2, Tailwind CSS 4.3.5 (`@tailwindcss/vite`), class-variance-authority 0.7.1, clsx 2.1.1, tailwind-merge 3.7.3, aimlapi kit deps `@kobalte/core` 0.13.15, `@floating-ui/dom` 1.7.4, `tailwind-variants` 3.1.1, `unplugin-icons` 24.0.1, `@iconify-json/ph` 1.2.2, `@iconify-json/lucide` 1.2.169, dev tooling `dependency-cruiser` 17.4.3, `knip` 6.58.0, `jscpd` 5.4.4; Vitest 4.1.12 + jsdom 27.4.0 component/helper tests; `ui/dist` committed and embedded with `include_dir` 0.7.4; `tower` 0.5.3 (`util`) for the API/SPA dispatch; npm lockfile `ui/package-lock.json` | decided (D131, D132, D144, D237, D252, D254) |
| Anti-slop gates | Rust `cargo machete --skip-target-dir` + `cargo deny check bans`; UI `dependency-cruiser` 17.4.3, `knip` 6.58.0, `jscpd` 5.4.4 | decided (D254) |

Version policy: exact `=x.y.z` pins in the workspace `Cargo.toml` and `Cargo.lock`; bump
deliberately. Sources: research [spec-closeout-references](../docs/research/2026-12-23-spec-closeout-references.md) and [spec-closeout-additions](../docs/research/2026-12-23-spec-closeout-additions.md).

## OAuth (contract 0.4.0, D270–D272)

- **Provider contract `atomic-router:provider@0.4.0`**: WIT `setting-kind oauth`,
  `oauth-flow`, `oauth-client-auth`, `oauth-config`, `descriptor.oauth` (appended last);
  `descriptor_to_json` carries `oauth` (null when absent); 0.3.0 wasms are `incompatible`;
  guest builds `atomic-router-test-plugin`, `atomic-router-test-dep-plugin`,
  `atomic-router-provider-aimlapi` (3 wasm builds); host clippy/check/test exclude 4 crates
  (`provider-sdk` + the 3 wasm crates); provider `--lib` test list is 1 (aimlapi).
- **OAuth manager**: `crates/oauth` (`atomic-router-oauth`) + migration 0009 + 4 ops
  (36–40) + admin-listener callback + `atomic-router auth` CLI + `[oauth]` config; tokens
  injected into settings snapshots via `OauthTokens`/`ProviderHost::set_oauth`; tokens only
  in SQLite 0600 (`oauth_grants`), never returned/logged.
- **3D**: no new surface — `provider-aimlapi` `mesh_generate` media entry + `shared::media::scan_json`
  mesh fields (model_glb/model_mesh/model_urls/pbr_model/thumbnail); `/v1/3d/generations`
  deferred (Q88).

## Registries, plugin updates, scale and e2e smoke (D261–D269, D274)

- **Registries (D261)**: `registry.json` schema 1 (≤ 1 MiB, ≤ 256 plugins) in a GitHub
  repo's default branch, fetched with `If-None-Match` from
  `{github base}/<repo>/raw/HEAD/registry.json`; `[registries] default` boot-seeded with
  `github:aimlapi/atomic-router-plugins`; tables `registries` + `plugins.registry_id`
  (0007); ops 30–35; sha256 (+ optional size) verified before install, trust = GitHub
  owner (no minisign on the index, Q89); `ATOMIC_ROUTER_GITHUB_TOKEN` for private
  registries (sent to `github.com` and `raw.githubusercontent.com` only).
- **Install source grammar (D263)** and **actionable errors (D264)**: primary
  `https://github.com/<o>/<r>/releases/download/<tag>/<asset>` and `file:/abs/path.wasm`;
  aliases `github:<o>/<r>:<tag>:<asset>`, `/abs/path.wasm`; `…/releases/latest/download/<asset>`
  pinned at install; `registry:<id>` / `registry:<o>/<r>:<id>`; `replace` migrates an
  installed plugin; `details.hint`/`example`/`docs` on admin REST and MCP errors.
- **Plugin updates (D265, D266)**: `plugin_updates`/`plugin_update_meta`/`plugin_source_tags`
  (0008), `[update] plugin_check_interval_s = 21600`, registry index or GitHub
  `/releases/latest` fallback, exact-contract + `min_router_version` gate, manual apply
  ops 26–29, `Plugin.update`, `PluginsUpdates`/`PluginUpdateOutcome`/`PluginUpdateAllResult`.
- **Runtime scale (D267–D269)**: `provider-host/src/pool.rs` count+byte LRUs
  (`wasm_bytes_cache_mib` 128, `component_cache_max` 128, `component_cache_bytes_mib` 256),
  single-flight off-thread `compile_async`, Wasmtime precompiled cache under
  `<managed_dir>/cache/wasmtime` (`precompiled_cache` true, `precompiled_cache_mib` 512),
  `wasm_pooling` false; lazy boot via `descriptor_json`/`descriptor_hash` (0010), descriptor
  sweep (`descriptor_sweep_interval_s` 300), due-time sync (`plugins_due_sync` index,
  `catalog_sync_concurrency` 4), `/metrics` cache/pool gauges; N=1000 target boot ≤ 2 s,
  RSS ≤ 350 MiB (`scripts/bench-plugins.sh`).
- **E2E smoke (D274)**: `scripts/e2e-smoke.sh` + stdlib loopback stub
  `scripts/e2e_smoke_stub.py` (40 probes incl. realtime; `--profile boot`; zero provider
  traffic); CI `smoke` job (Linux `unshare -n`) and `release.yml` smoke matrix (Linux
  full tarball, macOS boot).
