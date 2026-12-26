# Implementation plan — workspace, phases, verification

How v1 was built (D78, D94, D97, D98, D107, D109). P0–P6 are implemented (plus the
drift-1 fix, D111–D116; Phase C1 aimlapi module, D117; Phase C3 fixes, D118–D120; Phase
D2 aimlapi all surfaces, D121; Phase D4 findings fix, D122–D123; Phase D7 realtime relay fix, D124; OpenRouter provider
module, D125; fal.ai provider module, D126; Monid tool provider module, D127; Jobs API
plugin, D128; system-prompt injection, D129; Hirebase plugin + `jobs` skill, D130; admin UI
(D131, D132; name resolution, authoring docs and Hirebase usage/estimate/skill accuracy, D137–D139; tool merge modes and prompt breakdown, D140; spend budget, `/v1/models` pricing/aliases, record counts/CSV, D141); contract 0.2.0 — dynamic catalogs, dependencies, atomic-mail, jev, jobs combo, public distribution and bundled docs, D147–D153; implementation of the dynamic-catalog, dependency, plugin and distribution design, D154–D174; final integration, bundled skills and live smoke, D175–D178; release matrix D179; installer progress, busy-port fallback, CLI listener overrides, `--help` docs and service mode, D180–D183; catalog sync after a key is set and admin UI sync states, D184–D186; connect info op, Connect page and client key UX, D190–D192; alias chain merge/pre-commit stream-error failover and Aliases page help, D187–D189; README slimming, user-docs consolidation and the bundled-skills budget, D193; v0.2.0 release prep, D194; docs/spec truth alignment for D180–D192, D195; Connect page Freehand commands/MCP warning/required-mode placeholder and admin UI clarity (plugin help map, records entry name, first-run checklist, login token), D209–D210; jobs/atomic-mail/records fixes, D206–D208; v0.2.0 tryout API/alias/error/merge/search fixes, D200–D205; bound-port discovery, service robustness, backup self-heal and file permissions, D196–D199; v0.2.0 tryout auth/docs/skills/release prep — `[mcp] require_token` + `admin_connect_info.mcp_requires_token`, docs/spec/skills truth pass with the bundled-skills budget raised to 48 KiB, workspace/UI/`[plugins] default` version v0.2.1, D211–D213; housekeeping skill, D214; EGM review 6 cleanup — connect key guidance/override/sample model, per-config systemd unit, CI/release hardening, UI a11y and helper tests, 64 KiB bundled-skills cap, docs truth pass, D231–D240; EGM core safety/performance fixes, D215–D230; test-only seams, graceful teardown and `scripts/coverage.sh`, D241; v0.3.0 prep + v0.2.1 acceptance lows (`service status`/`install` invalid-config best-effort, `plugins_refresh` short refs, `search_tool` relevance), D242; verification-gate drift repair, CI coverage job and D215–D241 docs truth pass, D243; v0.3.0 verification gate, D244; v0.3.1 release fixes (zero-price MCP tools bypass the spend budget, plugin remove short refs, version/default ids), D245); the v0.4.0 design wave (auto-update, D247; streaming keepalive + timeout model, D248; aimlapi-only default plugins, D249; anonymous usage telemetry, D250; user usage analytics rollups + query op, D251; admin UI on the aimlapi UI kit, D252; public presentation, D253; anti-slop gates, D254); this is
the boundary the implementation followed and the verification order that runs today; the
v0.4.0 implementation streams (timeouts D248, update D247, analytics D251, UI D252,
tooling D254), integration (D256) and the v0.4.0 review-wave fixes (D257) followed.
**ADR bound: D1–D258** (the ledger has no D163–D164 entries — numbering gap
documented in D239; D1–D258 minus that gap is 256 entries).

## Workspace layout

Cargo workspace at the repo root. Packages are named `atomic-router-<name>`; directories are
`crates/<name>` (so `crates/test-plugin` is package `atomic-router-test-plugin`).
Workspace members: the 27 crates below — the 16 P0–P6 crates plus `provider-aimlapi` (Phase C1),
`provider-openrouter` (D125), `provider-fal` (D126), `provider-monid` (D127),
`provider-hirebase` (D130), `admin-ui` (D131), `provider-atomic-mail` (D149),
`provider-jev` (D150), `provider-jobs` (D151) and `test-dep-plugin` (D148), plus the
v0.4.0 host crate `update` (D247) — the `telemetry-report` crate is deferred with the
rest of anonymous usage telemetry (design-only in v0.4.0, D255); resolver = 3; edition
2024; exact `=x.y.z` pins (D75, D106); `Cargo.lock` committed. The new crate is a host
crate: the verification commands below are unchanged (it is in the workspace and in the
excluded-from-guest list like every host crate; the eleven excluded crates stay the
same).

| crate dir | package | owns | component |
| --- | --- | --- | --- |
| `crates/atomic-router` | `atomic-router` | binary `atomic-router`; bootstrap: parse `--config` and listener overrides, load config, open store, build components, bind three listeners (busy port → OS-assigned fallback, D180), boot default plugins, run; `service` login-service management (D182) | composition root |
| `crates/config` | `atomic-router-config` | boot config schema (`config/default.toml` embedded), first-boot write, path resolution, validation, bootstrap order | `config` |
| `crates/store` | `atomic-router-store` | SQLite connection, migrations (`migrations/0001_init.sql`), typed queries, all writes, the `SettingsSource` implementation (D102) | `store` |
| `crates/telemetry` | `atomic-router-telemetry` | request/attempt records, bounded channel + writer task, drop counter, cost computation (D62), retention prune | `telemetry` |
| `crates/catalog` | `atomic-router-catalog` | descriptor ingestion (calls `shared::validate`), catalog snapshot, aliases, FTS5 index + `search_tool`, refresh (admin + lazy), `sort_price` writes | `catalog` |
| `crates/routing` | `atomic-router-routing` | `plan(surface, model_name)` → ordered chain with aliases + `sort_price`; pure policy | `routing` |
| `crates/translation` | `atomic-router-translation` | Switchyard adapter: decode/encode the 3 chat wire formats, decisions, audio, embeddings; normalized JSON payloads; `extensions`; error mapping; tool-call extraction/injection; `inject_system_prompt` (D129) | `translation` |
| `crates/provider-host` | `atomic-router-provider-host` | Wasmtime engine, WIT bindings (`wit/provider.wit`), instance pool, `describe`/`install`/`invoke`, streams, realtime sessions, host imports (settings snapshot via injected `SettingsSource`, `http-fetch` allowlist, WS, log, clock), budgets, deadlines, cancellation | `provider_host` |
| `crates/ingress` | `atomic-router-ingress` | data-plane axum router (route table D76), wire-format detection, the system-prompt injection (D129) and catalog tool merge into chat `tools` (D88), attempt loop + wire/content commit points (D56, D248), tool-resolution loop (D61/D88/D90), SSE/WS encoding, request id, error encoding, realtime WebSocket | `ingress` |
| `crates/mcp` | `atomic-router-mcp` | `rmcp` 3.x Streamable HTTP server at `/mcp`: tools/list, tools/call, `search_tool`, admin tools (from `control`), skills, `instructions` | `mcp` |
| `crates/control` | `atomic-router-control` | the 25 admin operations as annotated functions (20 + update 4 + analytics 1, D247, D251; telemetry ops planned, D255), axum admin router, REST bearer token check, `admin_connect_info` connection info (D190) | `control` |
| `crates/control-macros` | `atomic-router-control-macros` | `#[admin_op]` proc-macro: REST route + MCP tool schema from one function | `control` |
| `crates/update` | `atomic-router-update` | self-update: GitHub release check, minisign verification of `SHA256SUMS`, staged download, apply/restart, crash-loop guard, post-update plugin refresh (D247) | `update` |
| `crates/shared` | `atomic-router-shared` | `RouterError` + envelopes, surface/wire-format/kind enums, ids (UUIDv7), `price`/`sort_price`, naming/slug normalization, `validate` (D84 descriptor rules, D97), `settings::SettingsSource` (D102) | cross-cutting |
| `crates/provider-sdk` | `atomic-router-provider-sdk` | guest-side re-export of the `wit-bindgen` bindings for plugin authors | guest SDK |
| `crates/conformance` | `atomic-router-conformance` | provider conformance kit: runs the contract matrix against any `.wasm` plugin | tests |
| `crates/test-plugin` | `atomic-router-test-plugin` | a small Rust wasm provider module used by integration tests (behavior matrix and `incompatible` feature below) | test double |
| `crates/provider-aimlapi` | `atomic-router-provider-aimlapi` | AI/ML API wasm provider module (`aimlapi`): chat, embedding, decision, audio_tts, audio_stt, realtime, eight opaque tool/media entries + dynamic catalog (~450 models + ~980 `aimlapi_tools_*` entries), static 12-model baseline, settings (`api_key`, `base_url`, `tools_base_url`) | provider module |
| `crates/provider-openrouter` | `atomic-router-provider-openrouter` | OpenRouter wasm provider module (`openrouter`): chat (streaming, tools, extensions, usage/cost), embedding, dynamic catalog synced from `/api/v1/models` + `/api/v1/embeddings/models` (~530 chat + ~40 embedding models, 16-model keyless baseline, TTL 86400; D147/D156), settings (`api_key`, `base_url`, `http_referer`, `title`), host `openrouter.ai` | provider module |
| `crates/provider-fal` | `atomic-router-provider-fal` | fal.ai wasm provider module (`fal`): eight curated `media` entries on the fal Queue API (`image_generate`, `image_edit`, `video_generate`, `video_get`, `audio_tts`, `audio_stt`, `upscale`, `background_remove`) with static estimates plus the dynamic ~1,500-endpoint catalog (skipping the curated endpoints) and the static `fal_schema` tool (TTL 86400; D147/D157), settings (`api_key`, `base_url`, `start_timeout_s`, `poll_ms`, `api_base_url`, `fal_base_url`), hosts `queue.fal.run`, `api.fal.ai`, `fal.ai` | provider module |
| `crates/provider-monid` | `atomic-router-provider-monid` | Monid wasm tool-provider module (`monid`): eight static `tool` entries (`monid_discover`, `monid_inspect`, `monid_run`, `monid_run_get`, `monid_run_stop`, `monid_balance`, `monid_catalog`, `monid_whoami`) plus the ~5,300-endpoint dynamic catalog (`monid_<provider>_<slug>`) on the Monid API, bundled `monid` skill, run cost as `measures.usd`, settings (`api_key`, `base_url`, `max_cost_usd`, `tag`), host `api.monid.ai` | provider module |
| `crates/provider-hirebase` | `atomic-router-provider-hirebase` | Hirebase wasm tool-provider module (`hirebase`): sixteen `tool` entries (`hirebase_estimate`, `hirebase_usage`, `hirebase_search_jobs`, `hirebase_neural_search`, `hirebase_get_job`, `hirebase_lookup_jobs`, `hirebase_insights`, `hirebase_salary_benchmark`, `hirebase_task_status`, `hirebase_search_companies`, `hirebase_get_company`, `hirebase_company_jobs`, `hirebase_embed_resume`, `hirebase_job_categories`, `hirebase_industries`, `hirebase_contacts`) on the Hirebase API (`https://api.hirebase.org`), bundled `hirebase` skill (the tool reference), cost as `measures.usd`, settings (`api_key`, `base_url`), host `api.hirebase.org` | provider module |
| `crates/provider-atomic-mail` | `atomic-router-provider-atomic-mail` | Atomic Mail wasm tool-provider module (`atomic-mail`): the hosted MCP server's 14 tools as dynamic `mail_*` entries over `http-fetch` JSON-RPC (JSON and SSE), bundled `atomic-mail` skill, settings (`api_key`, `base_url`), host `mcp.atomicmail.ai` (D149) | provider module |
| `crates/provider-jev` | `atomic-router-provider-jev` | TypeSafe Jev wasm decision-provider module (`jev`): `POST /v1/systemone` + `GET /v1/models`, `noul`/`choice`/`score`/`box` decision envelope, dynamic model sync, settings (`api_key`, `base_url`), host `api.typesafe.ai` (D150) | provider module |
| `crates/provider-jobs` | `atomic-router-provider-jobs` | jobs combo wasm provider module (`jobs`): six `jobs_*` workflow tools and the bundled `jobs` skill over the `hirebase`, `atomic-mail` and `jev` dependencies via `call-plugin` (D151) | combo provider module |
| `crates/test-dep-plugin` | `atomic-router-test-dep-plugin` | tiny wasm dependency fixture (`dep_echo`) used by `test-plugin`'s `dep-caller` feature and the conformance kit (D148) | test double |
| `crates/admin-ui` | `atomic-router-admin-ui` | the embedded admin SPA (`include_dir!` of committed `ui/dist`, D131) and the admin-listener dispatch: `/api/v1/admin/*` → `control`, every other path → the SPA with cache headers (D132) | `admin_ui` |

### File manifest (repository-relative, exact)

Every file below exists by the end of the phase named in the allowlist; no other source
file is created in its crate.

```
Cargo.toml  Cargo.lock  rust-toolchain.toml  .gitignore  AGENTS.md  README.md
wit/provider.wit
wit/deps/clocks.wit  wit/deps/random.wit  wit/deps/filesystem.wit
config/default.toml
skills/atomic-router/SKILL.md
skills/add-a-plugin/SKILL.md

crates/atomic-router/Cargo.toml
crates/atomic-router/src/main.rs
crates/atomic-router/src/lib.rs
crates/atomic-router/src/service.rs
crates/atomic-router/src/runinfo.rs
crates/atomic-router/tests/harness.rs
crates/atomic-router/tests/support/mod.rs
crates/atomic-router/tests/p0_boot.rs
crates/atomic-router/tests/p1_install.rs
crates/atomic-router/tests/p2_chat.rs
crates/atomic-router/tests/p3_tools.rs
crates/atomic-router/tests/p4_mcp_admin.rs
crates/atomic-router/tests/p5_surfaces.rs
crates/atomic-router/tests/p6_lifecycle.rs
crates/atomic-router/tests/p7_system_prompt.rs
crates/atomic-router/tests/p7_admin_ui.rs
crates/atomic-router/tests/p8_security_ops.rs
crates/atomic-router/tests/p9_cost_prompt.rs
crates/atomic-router/tests/p10_wire_media.rs
crates/atomic-router/tests/p15_alias_fallback.rs
crates/atomic-router/tests/p16_connect.rs
crates/atomic-router/tests/p17_ops.rs
crates/atomic-router/tests/p18_api_fixes.rs
crates/atomic-router/tests/p19_admin_rest_errors.rs
crates/atomic-router/tests/p20_ingress_failures.rs
crates/atomic-router/tests/p21_mcp_errors.rs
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
crates/translation/src/errors.rs crates/translation/src/prompt.rs
crates/translation/tests/decode_goldens.rs

crates/provider-host/Cargo.toml crates/provider-host/src/lib.rs
crates/provider-host/src/engine.rs crates/provider-host/src/bindings.rs
crates/provider-host/src/pool.rs crates/provider-host/src/invoke.rs
crates/provider-host/src/realtime.rs crates/provider-host/src/host_api.rs
crates/provider-host/tests/host_api_limits.rs

crates/ingress/Cargo.toml     crates/ingress/src/lib.rs
crates/ingress/src/routes.rs  crates/ingress/src/surfaces.rs
crates/ingress/src/realtime.rs crates/ingress/src/attempts.rs
crates/ingress/src/tool_loop.rs
crates/ingress/src/models.rs  crates/ingress/src/errors.rs
crates/ingress/src/security.rs crates/ingress/src/images.rs

crates/mcp/Cargo.toml         crates/mcp/src/lib.rs
crates/mcp/src/server.rs      crates/mcp/src/tools.rs
crates/mcp/src/skills.rs      crates/mcp/src/hosts.rs

crates/control/Cargo.toml     crates/control/src/lib.rs
crates/control/src/auth.rs    crates/control/src/router.rs
crates/control/src/plugins.rs crates/control/src/settings.rs
crates/control/src/aliases.rs crates/control/src/models.rs
crates/control/src/tools.rs   crates/control/src/records.rs
crates/control/src/connect.rs crates/control/src/ops.rs

crates/control-macros/Cargo.toml  crates/control-macros/src/lib.rs

crates/shared/Cargo.toml      crates/shared/src/lib.rs
crates/shared/src/error.rs    crates/shared/src/surface.rs
crates/shared/src/price.rs    crates/shared/src/naming.rs
crates/shared/src/validate.rs crates/shared/src/settings.rs
crates/shared/src/auth.rs     crates/shared/src/budget.rs
crates/shared/src/media.rs    crates/shared/src/text.rs

crates/provider-sdk/Cargo.toml  crates/provider-sdk/src/lib.rs

crates/conformance/Cargo.toml crates/conformance/src/lib.rs
crates/conformance/src/main.rs crates/conformance/src/matrix.rs
crates/conformance/tests/cli.rs
crates/conformance/tests/run_test_plugin.rs
crates/conformance/tests/run_network_plugins.rs
crates/conformance/fixtures/openai_chat/{request_tool_call,response_tool_call,stream_text_and_tool_delta,stream_error}.json
crates/conformance/fixtures/openai_responses/{request_tool_call,response_tool_call,stream_text_and_tool_delta,stream_error}.json
crates/conformance/fixtures/anthropic_messages/{request_tool_call,response_tool_call,stream_text_and_tool_delta,stream_error}.json
crates/conformance/fixtures/wasm/incompatible.wasm
crates/test-plugin/Cargo.toml  crates/test-plugin/src/lib.rs
crates/provider-aimlapi/Cargo.toml  crates/provider-aimlapi/src/lib.rs
crates/provider-aimlapi/src/catalog.rs crates/provider-aimlapi/src/decision.rs crates/provider-aimlapi/src/audio.rs
crates/provider-aimlapi/src/realtime.rs crates/provider-aimlapi/src/opaque.rs
crates/provider-openrouter/Cargo.toml  crates/provider-openrouter/src/lib.rs
crates/provider-fal/Cargo.toml  crates/provider-fal/src/lib.rs
crates/provider-fal/src/opaque.rs  crates/provider-fal/src/schemas.rs
crates/provider-monid/Cargo.toml  crates/provider-monid/src/lib.rs
crates/provider-monid/src/catalog.rs  crates/provider-monid/src/opaque.rs  crates/provider-monid/SKILL.md
crates/provider-hirebase/Cargo.toml  crates/provider-hirebase/src/lib.rs
crates/provider-hirebase/src/tools.rs  crates/provider-hirebase/SKILL.md
crates/provider-atomic-mail/Cargo.toml  crates/provider-atomic-mail/src/lib.rs
crates/provider-atomic-mail/src/mcp.rs  crates/provider-atomic-mail/src/catalog.rs  skills/atomic-mail/SKILL.md
crates/provider-jev/Cargo.toml  crates/provider-jev/src/lib.rs  crates/provider-jev/src/decision.rs
crates/provider-jev/src/catalog.rs
crates/provider-jobs/Cargo.toml  crates/provider-jobs/src/lib.rs  crates/provider-jobs/src/profile.rs
crates/provider-jobs/src/resume.rs  crates/provider-jobs/src/tools.rs  crates/provider-jobs/src/fsutil.rs
skills/jobs/SKILL.md
crates/test-dep-plugin/Cargo.toml  crates/test-dep-plugin/src/lib.rs
crates/store/migrations/0002_prompt_breakdown.sql  crates/store/migrations/0003_media_output.sql
crates/store/migrations/0004_dynamic_catalogs_dependencies.sql
crates/atomic-router/tests/p11_dynamic_catalogs.rs  crates/atomic-router/tests/p12_dependencies.rs
crates/atomic-router/tests/p13_distribution.rs
crates/atomic-router/tests/p14_service.rs
skills/atomic-router-plugins/SKILL.md  skills/atomic-router-security/SKILL.md
install.sh

crates/admin-ui/Cargo.toml  crates/admin-ui/src/lib.rs  crates/admin-ui/build.rs
ui/package.json  ui/package-lock.json  ui/vite.config.ts  ui/vitest.config.ts  ui/tsconfig.json  ui/index.html
ui/README.md  ui/public/favicon.svg  ui/src/** (incl. `ui/src/lib/helpers.test.ts`)  ui/dist/** (committed Vite build, embedded)
scripts/coverage.sh
```

`AGENTS.md` gains the Commands block once P0 lands; `Cargo.lock` is committed;
`.gitignore` ignores `/target`.

### Allowed internal dependencies

No edge outside this table (enforced by `crates/atomic-router/tests/workspace_deps.rs` via
`cargo metadata`); external dependencies follow the exact pins (D75, D106):

| crate | may depend on (internal) |
| --- | --- |
| `shared` | — |
| `config` | `shared` |
| `store` | `shared` |
| `provider-host` | `shared` |
| `telemetry` | `shared`, `store`, `provider-host` |
| `catalog` | `shared`, `store`, `provider-host` |
| `routing` | `shared`, `catalog` |
| `translation` | `shared` |
| `control-macros` | — |
| `control` | `shared`, `store`, `catalog`, `provider-host`, `control-macros`, `update` |
| `update` | `shared`, `config`, `store` |
| `ingress` | `shared`, `translation`, `routing`, `catalog`, `provider-host`, `telemetry` |
| `mcp` | `shared`, `catalog`, `provider-host`, `control`, `telemetry` |
| `provider-sdk` | — |
| `conformance` | `shared`, `provider-host`, `translation` |
| `test-plugin` | `provider-sdk` |
| `test-dep-plugin` | `provider-sdk` |
| `provider-aimlapi` | `provider-sdk` |
| `provider-openrouter` | `provider-sdk` |
| `provider-fal` | `provider-sdk` |
| `provider-monid` | `provider-sdk` |
| `provider-hirebase` | `provider-sdk` |
| `provider-atomic-mail` | `provider-sdk` |
| `provider-jev` | `provider-sdk` |
| `provider-jobs` | `provider-sdk` |
| `admin-ui` | `control` |
| `atomic-router` | every workspace crate except `conformance`, `test-plugin` |

## Phases — write allowlist

Each phase creates/modifies only the files listed for it, plus the **standing wiring
allowance**: any phase may edit a crate's `Cargo.toml` and `src/lib.rs`/`src/main.rs` (to
declare, expose or wire files that phase creates), the composition root's
`crates/atomic-router/src/{main.rs,lib.rs}`, `crates/atomic-router/tests/harness.rs`,
`crates/atomic-router/tests/support/**` and `Cargo.lock`. No other file changes. Every
phase leaves the workspace building and `cargo test --workspace` green.

| phase | files created or modified | checkpoint |
| --- | --- | --- |
| **P0 skeleton** | root `Cargo.toml` (16 members; 17 after C1, 18 after D125, 19 after D126, 20 after D127, 21 after D130), `Cargo.lock`, `rust-toolchain.toml`, `.gitignore`, `AGENTS.md`, `README.md`; `config/default.toml`; `crates/shared/**` (all seven files: `lib`, `error`, `surface`, `price`, `naming`, `validate`, `settings`); `crates/config/**`; `crates/store/**` (incl. `migrations/0001_init.sql`); `crates/atomic-router/{Cargo.toml,src/main.rs,src/lib.rs,tests/harness.rs,tests/p0_boot.rs}`; `Cargo.toml` + `src/lib.rs` stub for the other 12 crates (`telemetry`, `catalog`, `routing`, `translation`, `provider-host`, `control-macros`, `provider-sdk`, `conformance`, `test-plugin`, and the `ingress`, `mcp`, `control` stubs as 404/405 routers) | `cargo check --workspace --all-targets` (host crates, see Verification); `p0_*` tests green |
| **P1 provider host + install** | `wit/provider.wit`, `wit/deps/{clocks,random,filesystem}.wit`, `crates/provider-sdk/**`, `crates/provider-host/**` (engine, bindings, pool, invoke, host_api, lib), `crates/test-plugin/**`, `crates/control-macros/**`, `crates/control/{auth.rs,router.rs,plugins.rs,settings.rs}`, `crates/catalog/{snapshot.rs,ingest.rs,lib.rs}`, `crates/shared/{error.rs,naming.rs}`, `crates/store/{plugins.rs,settings.rs}`, `crates/atomic-router/tests/{p1_install.rs,support/mod.rs}`, `crates/conformance/fixtures/wasm/incompatible.wasm` | install the test plugin; models/entries/settings in DB and `admin_plugins_get`; settings writable via the admin REST API; the `incompatible.wasm` fixture committed |
| **P2 chat vertical** | `crates/translation/{lib.rs,chat.rs,errors.rs,extensions.rs,tools.rs}`, `crates/routing/**`, `crates/catalog/{refresh.rs,lib.rs}`, `crates/ingress/{lib.rs,routes.rs,chat.rs,attempts.rs,errors.rs,models.rs}`, `crates/telemetry/{lib.rs,cost.rs,writer.rs}`, `crates/provider-host/src/invoke.rs`, `crates/atomic-router/tests/p2_chat.rs`; deviation: `wit/provider.wit` (`invoke: async func`), `crates/test-plugin/src/lib.rs`, rebuilt `incompatible.wasm`, root `Cargo.toml` lint (`result_large_err`) | a chat stream through `test-plugin`, failover across two local plugins, request + attempt rows, lazy refresh |
| **P3 three chat formats + tool resolution** | `crates/translation/{chat.rs,tools.rs,extensions.rs}`, `crates/ingress/{tool_loop.rs,routes.rs}`, `crates/catalog/src/lib.rs` (`ToolEntry`, `tool_entry_by_mcp_name`), `crates/conformance/fixtures/{openai_chat,openai_responses,anthropic_messages}/*.json`, `crates/atomic-router/tests/p3_tools.rs` | tool loop with the test plugin's tool; golden stream fixtures |
| **P4 MCP + admin** | `crates/mcp/**`, `crates/control/**` (all ops, `router.rs`, `auth.rs`), `crates/control-macros/src/lib.rs`, `crates/catalog/{search.rs,refresh.rs,lib.rs}`, `crates/atomic-router/tests/{p4_mcp_admin.rs,workspace_deps.rs}` | an MCP client calls a tool, searches, installs a plugin, edits a price; REST/MCP parity; allowlist test |
| **P5 remaining surfaces** | `crates/translation/{decisions.rs,audio.rs,embedding.rs}`, `crates/ingress/{routes.rs,surfaces.rs,realtime.rs}`, `crates/provider-host/{invoke.rs,realtime.rs}`, `crates/test-plugin/src/lib.rs` (realtime relay fix), `crates/atomic-router/tests/p5_surfaces.rs` | one request per surface; realtime open/close/rejects with the test plugin |
| **P6 skills + lifecycle polish** | `skills/atomic-router/SKILL.md`, `skills/add-a-plugin/SKILL.md`, `crates/mcp/{skills.rs,lib.rs}`, `crates/telemetry/src/prune.rs`, `crates/control/src/lib.rs` (`install_bytes`), `crates/conformance/**` (kit + JSON fixtures; `wasm/incompatible.wasm` is P1's), `crates/atomic-router/src/lib.rs` (boot defaults), `crates/atomic-router/tests/{p6_lifecycle.rs,p4_mcp_admin.rs}` (skills count 1→3) | full suite + conformance against `test-plugin` |
| **Admin UI** (post-P7, D131–D132) | `ui/**` (source + committed `ui/dist`), `crates/admin-ui/**`, `crates/atomic-router/tests/p7_admin_ui.rs`, `crates/atomic-router/Cargo.toml`, `crates/atomic-router/src/lib.rs`, `crates/atomic-router/tests/workspace_deps.rs`, root `Cargo.toml` (`admin-ui` member, `include_dir`, `tower`), `config/default.toml` comment | SPA embedded and served on the admin listener; admin API unchanged; `p7_admin_ui_*` green, full sequence green without Node |

**Recorded deviations** (what actually shipped outside the rows above; the final tree is
consistent):

- **P1**: `wit/deps/{clocks,random,filesystem}.wit` are in the manifest above; the WIT keyword
  escapes, world `provider-world`, `invocation.inbound` and `async invoke` are final
  (`spec/provider-contract.md`, D111); the guest build is plain cargo (D112).
- **P2**: `invoke` became `async func` (WIT + test-plugin + fixture rebuilt) because
  `wit-bindgen` 0.64 only gives WIT-async exports a task context; root `Cargo.toml` allows
  `clippy::result_large_err` (switchyard enables `serde_json/preserve_order`).
- **P3**: the handler lives in `crates/ingress/src/tool_loop.rs`; the old P2
  `crates/ingress/src/chat.rs` was left uncompiled (`pub mod chat` removed) and was deleted
  from the tree as dead code (D116); `crates/translation/src/errors.rs` was reused without
  edits; `crates/atomic-router/Cargo.toml` gained `atomic-router-translation` as a dev-dependency (also a normal dependency since D140).
- **P5**: `crates/test-plugin/src/lib.rs` fixed the realtime relay (two latent bugs, wasm
  rebuilt); `crates/ingress/src/routes.rs` sets `DefaultBodyLimit::max(body_limit_bytes)`;
  `crates/provider-host/src/invoke.rs` exposes helpers `pub(crate)`; dev-deps `futures-util`,
  `tokio-tungstenite` and translation `base64` are in `Cargo.lock`.
- **P6**: `p6_conformance_against_test_plugin` lives in
  `crates/conformance/tests/run_test_plugin.rs` (the dependency allowlist forbids
  `atomic-router → conformance`); `crates/control/src/lib.rs` gained `install_bytes`;
  `crates/atomic-router/tests/p4_mcp_admin.rs` updated the skills counts 1→3;
  `crates/atomic-router/Cargo.toml` moved `reqwest` to dependencies; `telemetry` gained a
  `tempfile` dev-dependency.
- **fix-sA (D180–D183)**: `crates/atomic-router/src/lib.rs` (busy-port fallback,
  `ListenOverrides`, `bind_listener`), `crates/config/src/schema.rs`
  (`apply_listen_overrides`, listener validation helper), `crates/atomic-router/src/main.rs`
  (listener flags, `--help` docs, `service` subcommand), new
  `crates/atomic-router/src/service.rs`, `install.sh` (step lines, `--progress-bar` on a
  tty, `service install` by default, `ATOMIC_ROUTER_NO_SERVICE=1`), tests `p13_distribution`
  (progress/service cases) and new `p14_service`; no new dependencies, workflow unchanged
  (shellcheck already runs `install.sh`; the workspace test runs the new tests).
- **fix-sE (D196–D199)**: new `crates/atomic-router/src/runinfo.rs` (run.json read/write,
  pid + `/healthz` liveness, `RunGuard`); `crates/atomic-router/src/lib.rs` (run.json
  write/remove on graceful shutdown, `connect` reads run.json/honours `--*-addr`, managed
  tree permission tightening, boot self-heal call), `crates/atomic-router/src/main.rs`
  (`umask(0o077)`, help), `crates/atomic-router/src/service.rs` (per-config launchd label,
  EnvironmentVariables HOME/PATH, Umask, idempotent/race-free install with restore,
  run.json status, crash-loop log tail, foreign-job warning, private logs), `install.sh`
  (wait for run.json, actual URLs + fallback warnings, client key, admin token path,
  running-aware Next steps, nonzero exit on service failure/not-ready), `crates/config/src/
  bootstrap.rs` + `crates/control/src/{lib.rs,plugins.rs}` (0700/0600 creation, module
  self-heal on boot, effective plugin status parity), tests `p13_distribution`,
  `p14_service`, `p16_connect` and new `p17_ops`; workspace deps gain `libc` and
  `atomic-router` gains `sha2`, `serde` and tokio's `signal` feature; workflow unchanged.

## Test doubles and harness

**`crates/test-plugin` (`atomic-router-test-plugin`).** A component exporting
`describe`/`install`/`invoke`. Descriptor: models `test-chat` (chat; capabilities
`streaming`, `tools`; price `input_tokens` 1.0 / `output_tokens` 2.0 per 1000),
`test-embed` (embedding; `input_tokens` 1.0 per 1000), `test-decide` (decision; `requests`
0.01 per 1), `test-tts` (audio_tts; `seconds` 0.01 per 1), `test-stt` (audio_stt;
`seconds` 0.01 per 1), `test-realtime` (realtime; `seconds` 0.01 per 1); entries tool
`echo` (tags `echo`, `test`, `input_schema` `{"type":"object"}`, price `calls` 0.01 per
1) and media `image` (price `calls` 0.01 per 1); skill `test-skill`; hosts
`["127.0.0.1"]`; settings: `upstream_url` (url, default `http://127.0.0.1:18080`),
`api_key` (secret, required, no default), `behavior` (string, default `ok`), `tool_name`
(string, default `""`). A cargo feature `incompatible` (default off) makes `describe()`
return `contract = "atomic-router:provider@0.3.0"` while the module is still compiled
against the 0.1.0 WIT package (the `incompatible.wasm` fixture, D107). `describe()` needs
no settings and no network. `install()` calls `GET {upstream_url}/install` via
`http-fetch` and fails on a non-200. `invoke` first checks the required `api_key`:
unset/none → returns `provider-error{status:400, code:"missing_setting",
message:"api_key"}` (the `missing_setting` behaviour, any surface); else it forwards: for
every surface except realtime it sends `POST {upstream_url}/{surface}` with the canonical
token (`/chat`, `/decision`, `/audio_tts`, `/audio_stt`, `/embedding`, `/tool`, `/media`)
and returns the fake upstream's response; for `surface = realtime` it opens `ws-connect` to
`{upstream_url}/realtime` with the scheme changed to `ws` (canonical token `realtime`, no
POST) and relays the session. `behavior` overrides apply to `surface = chat` only: `ok`
(normal), `error` (`provider-error{status:500,code:"upstream_error"}`), `timeout` (blocks
until cancelled; tests set `first_event_ms = 100`), `trap` (`unreachable!()`), `bad_payload`
(invalid envelope bytes), `stream_error` (one `text_delta` then `finish` with error),
`tool_call` (one `tool_call` named by `tool_name`). All other surfaces always forward to
the fake upstream's response table.

**Fake upstream** (`crates/atomic-router/tests/support/mod.rs`): one shared axum server per
test binary, bound once on `127.0.0.1:0` (OS-assigned port) via `OnceLock`. Each test
registers a base path `/t/<id>` and passes the test plugin's `upstream_url`
(`http://127.0.0.1:<port>/t/<id>`) in `admin_plugins_install`'s `settings` map (D107); each
base path has its own response table behind a mutex — per surface a queue of canned
responses (default: the canned envelope for that surface), so a test scripts a sequence
(e.g. chat `tool_call` then final text), overrides one surface (e.g. a `tool` opaque
response with `is_error: true`) and inspects the received payloads. Under its base path it
serves: `GET /install` → 200 `{}` (500 toggles hook failure); `POST /{surface}` for the
canonical tokens (`chat`, `decision`, `embedding`, `audio_tts`, `audio_stt`, `tool`,
`media`) → the scripted response for that surface (`atomic-router.chat.response/v1`,
`atomic-router.decision.response/v1`, `atomic-router.embedding.response/v1`,
`atomic-router.audio_tts.response/v1`, `atomic-router.audio_stt.response/v1`, and
`atomic-router.opaque.response/v1` for `tool` and `media`) or a chat event stream;
`GET /realtime` accepts the module's WS. It also serves
`GET /org/repo/releases/download/<tag>/<asset>` → the test-plugin wasm for the GitHub
fetch override below.

**GitHub fetch (D99).** A GitHub asset is fetched with `GET
https://github.com/<org>/<repo>/releases/download/<tag>/<asset>` (redirects followed,
bounded by `install_ms` — shared with that install's hook call (D109) — ≤ `max_plugin_bytes`). `ATOMIC_ROUTER_GITHUB_BASE_URL` replaces
the `https://github.com` prefix; the harness sets it to the fake upstream's base URL, so
`p1_install_update_keeps_state` installs a `github:` plugin offline.

**Harness contract** (`crates/atomic-router/tests/harness.rs`): creates a temp managed dir
(`tempfile`), writes `config.toml` with `[listen] data = "127.0.0.1:0"`,
`mcp = "127.0.0.1:0"`, `admin = "127.0.0.1:0"`, a temp `[database] path`, and per-test
overrides written as the same valid schema keys (e.g. `tool_rounds = 1`, `total_ms`,
`first_event_ms`, `refresh_min_interval_ms = 0`); sets `ATOMIC_ROUTER_GITHUB_BASE_URL` for the child; spawns
`<repo>/target/debug/atomic-router --config <path>` (paths resolved from
`CARGO_MANIFEST_DIR/../..`); reads **stderr** until the line
`listening data=<addr> mcp=<addr> admin=<addr>` appears (logged once after all boot work,
timeout 10 s) and parses the three addresses; reads `admin.token` from the managed dir;
kills the child on drop. The test plugin wasm path is `ATOMIC_ROUTER_TEST_PLUGIN` if set,
else `<repo>/target/wasm32-wasip2/release/atomic_router_test_plugin.wasm`; if absent the
test fails with the build command.

**Fixture format** (`crates/conformance/fixtures/<wire_format>/<case>.json`, one JSON
document per case; `<wire_format>` ∈ `openai_chat`, `openai_responses`,
`anthropic_messages` — the canonical tokens, D95): request case
`{"client_request": {…}, "normalized_request": {…}}`; response case
`{"provider_response": {…}, "client_response": {…}}`; stream case
`{"provider_events": [chat.event/v1…], "client_sse": "<exact bytes>"}`. File names:
`request_<case>.json`, `response_<case>.json`, `stream_<case>.json` (cases above).
`fixtures/wasm/incompatible.wasm` is the test-plugin source built with the cargo feature
`incompatible` against the 0.1.0 WIT package (descriptor `contract =
"atomic-router:provider@0.3.0"`) — the describe-string mismatch branch of D84 (the stored
`contract` is that string; the type-check branch stores `""`). P1 creates and commits it:
`cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin --features incompatible &&
cp target/wasm32-wasip2/release/atomic_router_test_plugin.wasm
crates/conformance/fixtures/wasm/incompatible.wasm` (step 4 then rebuilds the good plugin
wasm, D112).

## Test plan — named cases

**P0** `p0_boot_first_run` (first boot writes config at the effective path, DB at
`user_version` 1, token 64 hex mode 0600, readiness line after boot; 404/405 per-listener
envelopes — OpenAI (data), admin, JSON-RPC `-32601` (MCP), D107);
`p0_config_unknown_key_rejected` (`[refresh]` → exit non-zero naming the key);
`p0_config_invalid_value_rejected` (zero timeout, `max_realtime_sessions > max_instances` →
exit non-zero naming the key, D101); `p0_config_paths_bootstrap` (`~` expansion, relative
DB path, `--config` absent file writes default there, port 0 binds);
`p0_store_migrations_cascade` (migration idempotent; children cascade on `plugin_key`
delete).

**P1** `p1_install_local_test_plugin` (installed with `settings: {"upstream_url":
"http://127.0.0.1:<port>/t/<id>"}`; row active, `described_at` set, catalog rows and
settings descriptors present); `p1_install_incompatible_record` (fixture wasm → Plugin
`status = incompatible`, `contract` string, `described_at = 0`, `hosts = '[]'`, module
copied, no catalog rows; reinstall same key replaces it); `p1_install_hook_failure_rolls_back`
(install with `settings.upstream_url` → `/install` 500 → 502 `install_failed` stage
`install`, nothing persisted, request settings included);
`p1_install_update_keeps_state` (github: plugin via the fake upstream; the operator price
is written directly through `store` on the `test-chat` model row — `price` and
`price_source = 'operator'`; new tag same key: id changes, settings value, operator price
and data dir survive); `p1_install_update_hook_failure_rolls_back` (hook 500 on update
restores the previous record/module/catalog, keeps child rows/settings/data dir,
`install_failed` stage `install`); `p1_remove_deletes_all`;
`p1_descriptor_validation` (unit table: every D84 rule → `invalid_descriptor` /
`invalid_skill`).

**P2** `p2_chat_stream_openai` (SSE deltas, `X-Request-Id`, one request + one attempt row
with cost; `upstream_url` passed at install, settings `api_key`/`behavior` set via the
admin REST API);
`p2_failover_before_commit` (first `error`, second `ok`: two attempts, second answers);
`p2_post_commit_error` (`stream_error`: error event, no failover); `p2_attempt_timeout`
(`timeout` → `timeout` 504, failover if next target exists); `p2_missing_setting` (no
`api_key` → 400 `configuration_error`; the plugin/setting are in `RouterError.details` and the
request record, the OpenAI envelope carries the message only, D114); `p2_unknown_model` (404 +
header, one lazy refresh retried; harness `refresh_min_interval_ms = 0`); `p2_total_deadline`
(config `total_ms` short → 504 `timeout`; `RouterError.details.deadline = "total_ms"`, named in
the envelope message); `p2_http_errors` (413 `payload_too_large`, 415 `unsupported_media_type`, 405
`method_not_allowed`, 404 `not_found` envelopes); `p2_models_listing` (`/v1/models`
OpenAI and Anthropic shapes, dedup, order by `id`, empty `first_id`/`last_id` null).

**P3** `p3_golden_chat_formats` (all fixture request/response/stream cases); `p3_extensions`
(unknown top-level client field re-emitted on the response of the same route — and on
every chunk when streaming — nested unknowns dropped); `p3_catalog_tools_merged` (client
`tools: []` → upstream sees catalog entries in `mcp_name` order; client-declared same name
not replaced); `p3_tool_loop_two_rounds` (chat response queue: `tool_call` then final
text; model tool call → tool attempt via `surface = tool`, `entry = manifest.name`, full
opaque envelope; tool-call events suppressed; `tool_rounds = 1`); `p3_tool_loop_client_shadow`;
`p3_tool_loop_limit_five` (`behavior = tool_call` on chat only); `p3_tool_error_result`
(chat queue: `tool_call` then final text; the `tool` response has `is_error: true` and is
fed back); `p3_media_entry_uses_media_ms` (attempt `kind = media`, `surface = media`).

**P4** `p4_admin_rest_auth` (no/wrong token 401, token ok); `p4_admin_all_ops_parity` (all
25 over REST and as MCP admin tools, same JSON, no token on MCP); `p4_mcp_pagination_order`
(unit with synthetic entries: sorted by name, page 100, cursor stable); `p4_price_edit`
(set operator price → survives refresh → reset restores plugin price; `sort_price`
recomputed); `p4_search_tool_fts` (mapping, phrase quoting, empty query, limit clamp,
`name = mcp_name`, bm25 ascending); `p4_aliases` (alias renames, canonical list, bad
target 400, shadow legal); `p4_records_filters` (limit/before cursor including
equal-`started_at` ties/model/kind/status, get with attempts); `p4_settings_hot_swap`
(in-flight snapshot kept, next invocation sees new value; `{"value": null}` clears);
`p4_admin_errors` (details shapes for 404/400/409 conflict — reserved name,
same-descriptor `mcp_name` collision, slug collision); `p4_admin_rest_validation` (admin
POST/PUT wrong or missing `Content-Type` → 415 `unsupported_media_type`; body over
`body_limit_bytes` → 413 `payload_too_large`); `p4_workspace_dependency_allowlist`.

**P5** `p5_decisions_route` (answers; no model 400; wrong-surface name 404);
`p5_embeddings_route`; `p5_audio_routes` (speech bytes content type; multipart
transcription); `p5_realtime_session` (101, event relay, request row + attempt row per
attempted target with `seconds` measure and cost, close 1000); `p5_realtime_rejects`
(missing model 400, unknown 404, 17th session 503 `overloaded` — the message names
`max_realtime_sessions`, `RouterError.details.limit = "max_realtime_sessions"`); `p5_realtime_precommit_failure` (server error
event + close 1011, one attempt row per attempted target);
`p5_realtime_usage` (`response.done` usage summed; `tokens_in = input_tokens − cached`,
`cached_tokens_in` recorded separately); `p5_realtime_client_event_relay` (client event
crosses to the upstream and its echo returns verbatim, D124).

**P6** `p6_bundled_skills` (list/get by URI, `resources/read`, plugin skill by slug;
bundled skills not rows in `skills`); `p6_boot_default_plugin` (unit with fake fetcher:
calls `atomic_router::boot_default_plugins(ids, &fetch, …)` in `crates/atomic-router/src/lib.rs`
with `fetch: &dyn Fn(&str) -> Result<Vec<u8>, String>` — missing key installed, present key
skipped, failure warns and boot continues); `p6_retention_prune` (old requests removed,
attempts cascade, 0 keeps); `p6_telemetry_drop` (full queue still answers; stderr carries
the WARN line `telemetry drop: queue full dropped=1`); `p6_conformance_against_test_plugin`
(the kit passes; lives in `crates/conformance/tests/run_test_plugin.rs`).

**Admin UI (D131, D132)** `p7_admin_ui_serves_spa_without_auth` (`/` 200 `text/html`
no-cache without auth = committed `ui/dist/index.html`; every referenced `/assets/*`
served with its content type + immutable cache and matching `ui/dist`; `/favicon.svg`;
deep client routes fall back to `index.html`; missing asset JSON 404; non-GET client route
JSON 405); `p7_admin_ui_keeps_admin_api_and_json_404` (admin route 401 without token, 200
with token; unknown `/api/v1/admin/*` 404 admin envelope still bearer-gated; wrong method
405; unknown `/api/...` paths stay JSON 404/405, never `index.html`);
`p7_admin_ui_embedded_dist_matches_disk` (every committed file under `ui/dist` is served
byte-identical to disk; embedded index equals `ui/dist/index.html`; referenced assets
exist on disk); `p7_admin_ui_bundle_covers_dependency_and_sync_views` (D147, D148, D184,
D186 UI strings in the committed bundle); `p7_admin_ui_plugin_json_carries_dependency_and_sync_fields`
(Plugin JSON carries D147/D148/D184/D186 fields: `dependencies`, `missing_dependencies`,
`catalog_ttl_s`, `synced_at`, `sync_error`, `missing_settings`, `models_count`,
`entries_count`).

**P7** `p7_system_prompt_every_client_format_stream_and_non_stream` (all three chat routes ×
stream/non-stream: the fake upstream sees the injected instruction as `messages[0]`, before
the client system message, once per request); `p7_system_prompt_disabled`;
`p7_system_prompt_custom_text`; `p7_system_prompt_mcp_url_override`;
`p7_system_prompt_wildcard_mcp_listener_maps_to_loopback` (`0.0.0.0:0` → loopback with the
bound port); `p7_system_prompt_idempotent` (exact and prefix matches);
`p7_system_prompt_tool_loop_keeps_single_copy` (stream and complete tool rounds);
`p7_system_prompt_not_injected_other_surfaces` (embedding, decision, audio_tts);
`p7_system_prompt_invalid_config_rejected` (bad `mcp_url` fails boot naming
`system_prompt.mcp_url`).

**P8 (D135, D136)** `p8_mcp_reveal_is_masked_by_default` (MCP `reveal=true` masked
without auth, plaintext with the admin bearer; REST reveal unchanged);
`p8_mcp_reveal_secrets_config_unlocks_reveal` (`[mcp] reveal_secrets = true`);
`p8_state_db_and_sidecars_are_0600` (DB, `-wal`, `-shm`, `admin.token` 0600; existing
0644 file tightened on open); `p8_mcp_host_allowlist_default_and_configured` (wrong Host
403, loopback 200, `[mcp] allowed_hosts` hostname 200, other 403, boot log);
`p8_mcp_wildcard_bind_accepts_lan_ip_literals` (`0.0.0.0:0` + LAN IP Host 200, hostname
403); `p8_non_loopback_bind_logs_warn` (three WARN lines, none on loopback);
`p8_health_ready_and_metrics` (`/healthz`, `/readyz` JSON on all listeners; `/metrics`
text with counters, no token leak, not the SPA fallback); `p8_admin_token_rotation_and_min_length`
(`rotate-admin-token` rewrites 0600, old token 401, new token 200 without restart; short
token fails boot); `p8_admin_ops_are_audit_logged` (INFO `admin op` line per REST/MCP op,
`ok=false` + error code on failure); `p8_local_plugin_install_failures_are_400_and_clean_up`
(missing/garbage local wasm 400 `invalid_request` field `source`, failed install leaves no
`plugins/<slug>` dir/rows); `p8_alias_charset_validation` (`/`, space rejected 400; valid
alias routes); `p8_data_plane_tokens_and_cors` (401 without/wrong token, Bearer and
x-api-key accepted, 204 preflight + ACAO on matching origin, default no CORS/405
OPTIONS); `p8_data_plane_rate_limit` (429 `overloaded`, `/healthz` exempt).

**Provider conformance kit** (`atomic-router-conformance`): given a `.wasm`, checks the
contract predicate, descriptor validation (`shared::validate`), `describe`, `install`, a
chat stream, an opaque tool/media call, an error return, and that it stays within budgets.
Host environment: the kit starts an in-process stub HTTP server on `127.0.0.1:0` and supplies a
static settings snapshot to `provider_host` (which reads it verbatim — defaults are
resolved by `store`, not `provider_host`, D102): every `url`-kind setting (optional included) →
`http://127.0.0.1:<port>/kit`, every other required setting → a kind-valid placeholder
(`secret`/`string` `"conformance"`, `bool` `"true"`, `number` `"1"`), every optional setting
with a declared default → its declared default text (an optional setting with no default is
left absent). The error-return snapshot is the same snapshot minus the required non-`url`
settings (required `url`-kind settings stay pointed at the stub). The runtime host allowlist
passed to `provider_host` is the descriptor's `hosts` plus `127.0.0.1` (D145): the stub is on
loopback, so network provider plugins (`base_url` rewritten to the stub) can reach it; the
descriptor itself is validated unchanged. The stub serves under `/kit`: the test plugin's
direct paths — `GET /kit/install` → 200 `{}`, `POST /kit/chat` → a canned chat event
stream, `POST /kit/{tool,media,decision,embedding,audio_tts,audio_stt}` → the matching
canned provider-contract envelopes — plus a catch-all for network plugins' upstream API
paths: `POST /*/chat/completions` → an OpenAI SSE stream (or a complete completion),
`POST /*/embeddings`, `POST /*/images/generations|edits`, `/v1/tools*` (aimlapi Agent
Tools), `/v1/run` and `/v1/runs/*` (a monid run object) vs `{}` for other `/v1/*` and
`/public/v1/*` (monid), `/v2/video/generations` and `/v2/generate/audio` (aimlapi terminal
jobs) vs hirebase `/v2/jobs/estimate` `{"cost":0}` and empty lists for other `/v2/*`,
and the fal queue submit (multi-segment `POST {base}/{endpoint_id}`)/poll/result
(`COMPLETED` with `{base}/_fal/status` and `{base}/_fal/result` URLs, then
`{"images":[...]}`); unknown paths are 404. Checks: a chat stream for a fixed `atomic-router.chat.request/v1` (one user message,
`stream: true`) whose events are valid `chat.event/v1` and end in `finish` (fixtures
compared via `translation`), skipped (`skipped: no chat model in descriptor`) when the
plugin declares no chat model; an opaque call on the first `tool` entry, else the first
`media` entry, invoked on that entry's surface (`surface = tool|media`, `entry` = the
manifest name; arguments are synthesized from its `input_schema` required fields when
possible, else `{}`, and when required fields exist `{}` is also probed and reported as
`correctly rejected invalid input` for a 400/422 `provider-error` or `is_error: true`
response, D138), skipped when the plugin has neither entry kind; an error return — a chat
invoke with every required non-`url` setting omitted from the snapshot, or that same opaque
invoke when there is no chat model → `provider-error` (the test plugin returns
`missing_setting`; a plugin with no required non-`url` settings passes on a valid result),
skipped when no chat model or opaque entry exists; budgets (`describe_ms`, `install_ms`,
`first_event_ms` when a chat model exists, `cpu_budget_ms`, `memory_mib`). Timing budget
defaults: `describe_ms` 5 s, `install_ms` 30 s, `first_event_ms` 30 s; the budget check
always prints the measured/budget timings. Library entries: `conformance::run(path) ->
Report` uses the default budgets; `conformance::run_with(path, Budgets) -> Report` takes
caller-supplied `describe_ms`/`install_ms`/`first_event_ms` (D146). CLI:
`cargo run -p atomic-router-conformance -- <plugin.wasm>` (or `--plugin <path>`) prints
one line per check and exits 0 when all pass, 1 otherwise; the CLI budgets can be
overridden with `ATOMIC_ROUTER_CONFORMANCE_DESCRIBE_MS`,
`ATOMIC_ROUTER_CONFORMANCE_INSTALL_MS` and `ATOMIC_ROUTER_CONFORMANCE_FIRST_EVENT_MS`
(integer milliseconds). `tests/run_test_plugin.rs` calls `run` on the built test-plugin
wasm (default budgets) and `tests/run_network_plugins.rs` calls `run_with_dependencies`
with generous budgets (120 s each) and the `jobs` dependency map (D148) on the eight
shipped provider plugin wasms (D175), because that test checks contract/surface
conformance rather than host speed and a cold wasmtime compile on a slow CI runner can
exceed the defaults.

**Golden fixtures** are compared in `p3_golden_chat_formats` and by the kit.

**D147–D153, D184–D186** `p11_dynamic_catalogs` (test-plugin dynamic fixture: static
before sync, snapshot entries after, install/admin-refresh/background TTL sync, sync
failure keeps the snapshot and sets `sync_error`, missing settings no-op leaves
`synced_at = 0` and lists `missing_settings`, setting the key wakes the loop immediately
(3600 s tick) and fills the catalog without `admin_plugins_refresh`, `admin_plugins_refresh`
still syncs; caps 8192/8192/16 MiB; merge default `matching`, `merge_max` cap and
`merged_tools`; empty price rules null pricing);
`p12_dependencies` (closure over the loopback GitHub stub: pinned id, same-repo key → same
tag, `/releases/latest` redirect, already installed, missing local dep, dependency failure
`stage = dependency`; `call-plugin` success/undeclared/unavailable/unknown entry/depth/
timeout/provider-error; nested attempts on one request; remove 409 `details.dependents`
and `force`; boot transitive default install; conformance `dependencies` + `call_plugin`);
`p13_release_version_consistency` (Cargo.toml, ui/package.json and `[plugins] default` ids share the release version, D235); `p13_distribution` (default config = one aimlapi GitHub id, D249; `ATOMIC_ROUTER_GITHUB_TOKEN` sent to
the stub and 404 message; `install.sh` fixture checksum/OS-arch/version/install-dir;
`--version`; bundled skills 4 + ≤ 64 KiB (D212, D238); `jobs` install pulls its three dependencies and
its first opaque call passes the conformance kit; D183: install step lines
Downloading/Verifying checksum/Installing/Starting service, service install by default,
`ATOMIC_ROUTER_NO_SERVICE=1` skips it; a failed service install prints the manual
commands and exits nonzero (1); after a successful install the installer waits for
`run.json` and prints the actual bound URLs, fallback warnings, the admin token path and
the client-key line — D196–D199).

**D180–D183** `p14_service`: `p14_boot_busy_port_falls_back_and_admin_is_reachable`
(occupied data port → same host on another OS-assigned port, fallback WARN, admin
`/healthz` 200 on the actual address); `p14_data_addr_override_zero_works_and_avoids_fallback`
(`--data-addr 127.0.0.1:0` replaces a busy configured port, no fallback WARN);
`p14_cli_addr_overrides_are_validated_like_config` (bad override / duplicate names the
flag); `p14_launch_agent_plist_contents` and `p14_systemd_unit_contents` (pure unit
generation: per-config launchd label, `EnvironmentVariables` HOME/PATH, `Umask 0077`,
XML/systemd escaping; D197); `p14_help_documents_config_ports_readiness_and_service`
(binary `--help` names config discovery, `[listen]` ports/port 0/busy fallback, the
readiness line on stderr, `--version`, `rotate-admin-token`, `service` subcommands and the
listener flags); `p14_macos_service_install_status_uninstall_with_launchctl_shim` and
`p14_linux_service_install_status_uninstall_with_systemctl_shim` (temp HOME + fake
`launchctl`/`systemctl` on PATH: install writes the default config and unit, install is
idempotent, status installed/loaded/running from `run.json` + `/healthz`, stop/start/restart,
uninstall removes the unit and keeps config/data; private logs 0700/0600).

**D196–D199 (fix E)** `p17_ops`: `p17_run_json_live_addresses_connect_and_clean_shutdown`
(run.json fields/mode 0600, `connect` prints the live bound URLs with no false note,
SIGTERM removes run.json); `p17_connect_reports_busy_port_fallback_and_listen_overrides`
(busy-port fallback and `--*-addr` override reflected in run.json/`connect`, fallback
`--*-addr` output, stale run.json note); `p17_service_status_uses_run_json_warns_foreign_job_and_shows_crash_loop_log`
(status from run.json + `/healthz`, crash-loop `running: no` + log tail, foreign plist
warning, stop/uninstall); `p17_macos_install_failure_restores_previous_service_and_returns_nonzero`
(kickstart backoff failure restores the old plist and returns nonzero);
`p17_macos_install_migrates_and_restores_legacy_label` (pre-D197 fixed label booted out
and removed on install, restored with the new label after a failed reinstall);
`p17_missing_module_self_heals_from_recorded_source` (restored DB without `plugins/`
re-fetches `module.wasm` from its GitHub id, 0600/0700 modes, plugin usable);
`p17_missing_module_failed_refetch_marks_error_and_list_get_parity` (failed re-fetch marks
`error` with `status_error`, REST list/get and MCP `admin_plugins_list` agree);
`p17_permissions_tightened_to_0700_and_0600` (existing 0755/0644 state tightened at boot,
new plugin dirs 0700 and module 0600).

**P16 client connection UX (D190–D192)** `p16_connect_rest_and_mcp_any_key_mode` (REST
`GET /api/v1/admin/connect` bearer-gated; MCP `admin_connect_info` parity (D231: data-plane and MCP key guidance separate, MCP snippets any-key unless `require_token = true`); URLs from the bound
listeners incl. port-0 ports in every snippet; `client_key.mode = "any"`, sample
`atomic-router-local`; counts after installing the test plugin: 1 plugin / 2 tools / six
models; no admin token in REST or MCP output; wrong method 405);
`p16_connect_required_data_tokens_mode` (`[auth] data_tokens` of 2 → `mode =
"required"`, `required_keys_count = 2`, note, no token values in REST or MCP output);
`p16_connect_cli_summary_live_and_fallback` (`atomic-router --help` lists `connect` and the client key rule (D240);
`atomic-router connect` against a live router prints bound URLs, count line, admin token
path, sample key, five client snippets and the skills URI, and never the admin token
value; with no router running it falls back to config-derived URLs and notes `run.json`,
the readiness line and the Connect page, keeping the D196 live-run.json path accurate);
`p16_connect_mcp_requires_token_flag` (D211: `mcp_requires_token` false in any-key mode,
true with `[mcp] require_token = true`, REST/MCP parity, MCP 401/200 with the data token);
`p16_connect_cli_prefers_admin_addr_override_before_configured` (D232: with no live
run.json, `connect --admin-addr` probes the override before `[listen].admin`).

**D200–D205** `p15_alias_fallback` (alias keys with `/`: `p15_alias_with_slash_shadows_canonical_model_and_merges_chain`
— `openai/gpt-4o-mini → mistralai/mistral-nemo` shadows, merges the chain and removal
restores the canonical row); `p18_api_fixes`: `p18_media_qualified_names_and_ambiguous_errors`
(provider-qualified `fal:image_generate`, priced-first ambiguity, resolvable example),
`p18_models_surface_filter` (`?surface=` filter and invalid value), `p18_upstream_attribution_and_missing_setting_hint`
(`X-Atomic-Router-Provider` + `details.provider`, missing-setting remediation),
`p18_budget_validates_model_before_budget`, `p18_admin_plugin_short_refs_and_empty_body_content_type`,
`p18_mcp_get_405_order_and_protocol_negotiation` (`GET`/`GET /mcp/` 405 `Allow: POST`,
`tools/list` order, `initialize` negotiation), `p18_search_tool_natural_query_ranking_and_hint`,
`p18_tool_merge_header_and_ordinary_prompt_cost` (`X-Atomic-Router-Merged-Tools`, stopword/
whole-word matching, default `merge_max = 32`). D206–D208: jobs provider unit tests
(job-text equivalence, estimate `limit: 0`/`total_matches`, profile validation/links,
Free-plan ingest fallback, send-resume validation/preview, private `/data` files) and
`p4_mcp_admin` `Record.entry`. D209–D210: `p7_admin_ui` bundle strings (Freehand
commands, MCP-is-admin warning, required-mode placeholder, plugin help map, records entry
name, first-run checklist, login token prominence, `[mcp] require_token` Connect note).
D211: `p8_mcp_require_token` (401 without/wrong token on `initialize`/`tools/call`/GET,
Bearer and `x-api-key` accepted, `/healthz` open, empty `data_tokens` config error),
`p16_connect_mcp_requires_token_flag`.

## Verification commands

Run in this order (the full order holds from C1):

```sh
cargo fmt --check
cargo clippy --workspace --exclude atomic-router-provider-sdk --exclude atomic-router-test-plugin --exclude atomic-router-test-dep-plugin --exclude atomic-router-provider-aimlapi --exclude atomic-router-provider-openrouter --exclude atomic-router-provider-fal --exclude atomic-router-provider-monid --exclude atomic-router-provider-hirebase --exclude atomic-router-provider-atomic-mail --exclude atomic-router-provider-jev --exclude atomic-router-provider-jobs --all-targets -- -D warnings
cargo clippy -p atomic-router-test-plugin -p atomic-router-test-dep-plugin -p atomic-router-provider-aimlapi -p atomic-router-provider-openrouter -p atomic-router-provider-fal -p atomic-router-provider-monid -p atomic-router-provider-hirebase -p atomic-router-provider-atomic-mail -p atomic-router-provider-jev -p atomic-router-provider-jobs --all-targets -- -D warnings
cargo check --workspace --all-targets --exclude atomic-router-provider-sdk --exclude atomic-router-test-plugin --exclude atomic-router-test-dep-plugin --exclude atomic-router-provider-aimlapi --exclude atomic-router-provider-openrouter --exclude atomic-router-provider-fal --exclude atomic-router-provider-monid --exclude atomic-router-provider-hirebase --exclude atomic-router-provider-atomic-mail --exclude atomic-router-provider-jev --exclude atomic-router-provider-jobs
cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-aimlapi
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-openrouter
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-fal
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-monid
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-hirebase
cargo build --release --target wasm32-wasip2 -p atomic-router-test-dep-plugin
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-atomic-mail
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-jev
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-jobs
cargo test -p atomic-router-provider-aimlapi --lib
cargo test -p atomic-router-provider-openrouter --lib
cargo test -p atomic-router-provider-fal --lib
cargo test -p atomic-router-provider-monid --lib
cargo test -p atomic-router-provider-hirebase --lib
cargo test -p atomic-router-provider-atomic-mail --lib
cargo test -p atomic-router-provider-jev --lib
cargo test -p atomic-router-provider-jobs --lib
cargo test --workspace --exclude atomic-router-provider-sdk --exclude atomic-router-test-plugin --exclude atomic-router-test-dep-plugin --exclude atomic-router-provider-aimlapi --exclude atomic-router-provider-openrouter --exclude atomic-router-provider-fal --exclude atomic-router-provider-monid --exclude atomic-router-provider-hirebase --exclude atomic-router-provider-atomic-mail --exclude atomic-router-provider-jev --exclude atomic-router-provider-jobs
cargo test -p atomic-router-conformance
```

Coverage and UI checks (not part of the ordering gate; run when touching coverage or `ui/`):
`scripts/coverage.sh --summary-only` (`cargo llvm-cov --workspace` with the same eleven excluded
crates; needs `cargo-llvm-cov`) and `cd ui && npm ci && npm run build && npm
run typecheck && npm run test`. CI runs clippy with `--all-targets` on the host workspace
and the ten guest crates, all eight provider `--lib` lines (including aimlapi), the UI
vitest suite and a coverage job. v0.4.0 additions (D254, D256): `cargo machete
--skip-target-dir` and `cargo deny check bans` (advisories workflow) in Rust;
`cd ui && npm run arch && npm run knip && npm run dup` (or `npm run check:arch`) for the
admin UI architecture, dead-code and duplication gates.

`rust-toolchain.toml` pins channel `1.100.1` with `components = ["rustfmt", "clippy"]`.
The eleven excluded crates (`atomic-router-provider-sdk` plus the ten wasm guest crates —
`atomic-router-test-plugin`, `atomic-router-test-dep-plugin`,
`atomic-router-provider-aimlapi`, `atomic-router-provider-openrouter`,
`atomic-router-provider-fal`, `atomic-router-provider-monid`,
`atomic-router-provider-hirebase`, `atomic-router-provider-atomic-mail`,
`atomic-router-provider-jev`, `atomic-router-provider-jobs`) — ship ten wasm32-wasip2
components built by the ten wasm build steps (`atomic-router-provider-sdk` is a guest-side
re-export with no binary); the clippy, check and workspace test lines exclude them (step 1 formats all
sources), though the second clippy line lints all their targets on the host target (D235)
and they run unit tests on the host target: `cargo test -p atomic-router-provider-aimlapi
--lib` runs the AI/ML API provider unit tests, `cargo test -p atomic-router-provider-openrouter --lib` runs the OpenRouter provider unit tests,
`cargo test -p atomic-router-provider-fal --lib` the fal provider unit tests,
`cargo test -p atomic-router-provider-monid --lib` the Monid provider unit tests,
`cargo test -p atomic-router-provider-hirebase --lib` the Hirebase provider unit tests,
`cargo test -p atomic-router-provider-atomic-mail --lib` the Atomic Mail provider unit
tests, `cargo test -p atomic-router-provider-jev --lib` the Jev provider unit tests and
`cargo test -p atomic-router-provider-jobs --lib` the Jobs combo provider unit tests.
`test-dep-plugin` is built before the workspace tests because the conformance kit's
dependency fixture reads it; the network-plugin conformance test maps the `jobs` plugin's
three dependencies to their local builds (D148). Per phase: **P0** runs steps 1–3 and the
workspace test (p0 tests only); **P1–P6** run the test-plugin build before the workspace
test (integration tests and the kit read the built wasm); **P6** runs the six P0–P6 steps
(the workspace test already includes the conformance test; the last step runs the kit on
its own); **C1** adds the aimlapi build as step 5; D125 adds the OpenRouter build and its
host-test line; D126 the fal build and line; D127 the Monid build and line; D130 the
Hirebase build and line; D149–D151 add the atomic-mail, jev and jobs builds and their host
unit-test lines (D147 adds the config/contract 0.2.0 host tests, D152 the distribution
tests). The admin UI (D131, D132) adds no step to this sequence: `ui/dist` is committed and
embedded by `crates/admin-ui` at compile time, so Rust builds and tests need no Node;
rebuild the SPA only when `ui/src` changes with `cd ui && npm ci && npm run build` (plus
`npm run typecheck`) and commit `ui/dist` with the source (`ui/README.md`). P1 also builds
and commits `crates/conformance/fixtures/wasm/incompatible.wasm` with the `incompatible`
recipe above (rebuilt for contract 0.2.0 in D147).
`ATOMIC_ROUTER_TEST_PLUGIN` overrides the wasm path for the integration tests.
EGM review-6 (D215–D230) added coverage in the existing suites and crate unit tests:
`p8_security_ops` (admin token fail-closed, `/mcp` rate limit + CORS, MCP spend budget),
`p12_dependencies` (nested `call-plugin` concurrency on a 4-slot pool), `p6_lifecycle`
(parallel default-plugin fetch barrier), `p11_dynamic_catalogs` (install returns due,
background sync runs/fails and sets `sync_error`), store/catalog/mcp/control/provider-host
unit tests (incremental FTS, keyset-paged `tools/list` over a 5k-entry fixture, entry-meta
cache invalidation, atomic `module.wasm` writes, wasm-cache invalidation, `github_fetch`
body cap, error-text sanitization).
EGM review-6 D241 added `p19_admin_rest_errors` (`p19_admin_method_not_allowed_and_unknown_path`,
`p19_admin_invalid_json_and_wrong_types_and_missing_args`,
`p19_admin_query_percent_decoding_valid_and_malformed`,
`p19_admin_ambiguous_plugin_short_reference_is_409_with_candidates`), `p20_ingress_failures`
(`p20_realtime_plain_get_without_upgrade_and_slot_release`,
`p20_realtime_pre_commit_upstream_close_records_error`,
`p20_realtime_post_commit_peer_close_relays_event_and_sends_1000`,
`p20_images_invalid_envelope_and_timeout_fail_cleanly`,
`p20_budget_precheck_realtime_and_stt_multipart`), `p21_mcp_errors`
(`p21_mcp_unknown_admin_tool_did_you_mean`, `p21_mcp_tool_trap_and_invalid_opaque_envelope`,
`p21_mcp_blob_resource_content_block`, `p21_mcp_lazy_refresh_timeout_returns_error_result`),
`provider-host/tests/host_api_limits` (redirect allowlist/cap, 64 MiB response cap, ws
header/url validation, ws send/recv frames), `translation/tests/decode_goldens`
(tool_use/tool_result, image and `tool_choice` decode goldens, response replay, envelope
errors) and `conformance/tests/cli` (kit CLI args, env budgets, usage errors). Provider
keyed-sync units live in the eight provider `--lib` suites; `scripts/coverage.sh` runs
`cargo llvm-cov --workspace` with the eleven excluded crates. CI (`.github/workflows/ci.yml`)
runs clippy with `--all-targets` on the host workspace and the ten guest crates, the
eight provider `--lib` suites (including aimlapi), `npm run test`, and the coverage job
(`scripts/coverage.sh --summary-only`).
The `--help` contract is checked by `cargo run -p atomic-router -- --help` and by
`p14_help_documents_config_ports_readiness_and_service` (the workspace test runs it).

**v0.4.0 implementation addendum (D247, D248, D251, D254, D256, D257).** Files added after
the P0–P6 manifest: `crates/update/**` (`atomic-router-update`),
`crates/store/migrations/0005_analytics.sql` + `0006_timeout_ms.sql`,
`crates/store/src/analytics.rs`, `crates/control/src/{analytics,update}.rs`; integration
files `crates/atomic-router/tests/p22_keepalive_timeouts.rs` … `p26_mcp_update_surface.rs`.
Usage telemetry (`crates/telemetry-report`) stays deferred (D255). Schema `user_version`
is 6 (migration 0006 adds `timeout_ms` to `models`/`entries`, D248). **Verification
addendum (D254, D257):** `cargo machete --skip-target-dir`, `cargo deny check bans`, and
the UI gates `npm run arch`, `npm run knip`, `npm run dup` (`npm run check:arch`) run
alongside the ordering gate; the review-wave fixes cover contract 0.3.0, header clamps,
update hardening, analytics concurrency, MCP arg flexibility, UI fixes and the
docs/coherence sweep. **Phase history:** the v0.4.0 design wave (D247–D254), the
implementation streams (timeouts, update, analytics, UI, tooling) and integration (D256)
closed with the review-wave fixes (D257); the ADR ledger has no D163–D164 entries (D239).
**Flows:** no new `spec/L3-flows/` files — update (D247) and analytics (D251) are folded
into `provider-load.md` / `mcp-admin.md` / `admin-ui.md`, and streaming keepalive/commit
points (D248) into `llm-chat-request.md` (see `docs/architecture.md` §8).
