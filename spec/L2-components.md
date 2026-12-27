# L2 — Components

The modules inside the `atomic-router` binary, their edges, and the invariants between them.
C4 *component* level. Terms: [`glossary.md`](./glossary.md).

```mermaid
flowchart LR
    ingress["ingress<br/>data-plane listeners · route table<br/>attempt loop · tool loop · request id"]
    mcp["mcp<br/>MCP server: tools · search_tool · health<br/>admin tools · skills · instructions<br/>Host allowlist · reveal gate"]
    routing["routing<br/>plan(surface, model_name) → ordered chain<br/>pure policy"]
    translation["translation<br/>Switchyard codecs<br/>wire format ↔ normalized JSON<br/>error mapping · extensions"]
    provider_host["provider_host<br/>Wasmtime · generic invoke · call-plugin<br/>streams · sessions · deadlines<br/>settings snapshot · sandbox"]
    catalog["catalog<br/>models · chains · aliases<br/>entries · skills · FTS5 index<br/>refresh · background sync loop"]
    control["control<br/>39 admin ops (REST + MCP macro)<br/>dependency resolver · remove guard<br/>registries · plugin updates · OAuth ops<br/>admin bearer token · audit log · ops metrics<br/>records counts/CSV · budget status · connect info<br/>update · analytics ops"]
    oauth["oauth<br/>discovery · DCR · PKCE S256 · state/iss<br/>refresh single-flight + rotation<br/>loopback callback · revocation"]
    update["update<br/>release check · minisign verify<br/>stage · apply/restart · boot guard<br/>default-plugin refresh (aimlapi only)"]
    admin_ui["admin_ui<br/>embedded SolidJS SPA (ui/dist)<br/>/api ↔ SPA dispatch · /healthz /readyz /metrics"]
    config["config<br/>boot settings file (read once)"]
    store[("store<br/>SQLite · the only DB toucher<br/>schema · migrations · rollups<br/>writer + read-only analytics reader")]
    telemetry["telemetry<br/>requests + request_attempts<br/>cost · retention · async writer<br/>hourly rollup upserts"]

    ingress -->|"plan(surface, model_name)"| routing
    routing -->|"reads facts"| catalog
    ingress -->|"decode · encode"| translation
    ingress -->|"invoke · stream"| provider_host
    ingress -->|"lookup tool"| catalog
    ingress -->|"records"| telemetry
    mcp -->|"resolve · search · skills"| catalog
    mcp -->|"opaque invoke"| provider_host
    mcp -->|"admin parity"| control
    mcp -->|"records"| telemetry
    catalog -->|"describe (install · refresh)"| provider_host
    provider_host -->|"invoke · stream"| modules["provider modules (wasm)"]
    control -->|"describe · install · configure"| provider_host
    control -->|"refresh"| catalog
    control -->|"writes"| store
    admin_ui -->|"/api/v1/admin/*"| control
    catalog -->|"derived rows · FTS"| store
    telemetry -->|"append records + rollups"| store
    control -->|"analytics query (via store reader)"| store
    control -->|"state · state.json"| update
    control -->|"OAuth flows · grants · tokens"| oauth
    oauth -->|"token in settings snapshot"| provider_host
    oauth -->|"grants · flows · configs"| store
```

`config` is read once by the binary's composition root at boot; it has no component edge.

## Invariants

1. **Only `translation` imports Switchyard** (`switchyard-protocol` + `-translation`, D75). It
   decodes client wire formats into the router-owned normalized JSON and encodes back (D2,
   D13). The wasm boundary is one generic `invoke` with JSON payload envelopes (D57).
2. **Only `provider_host` imports Wasmtime.** No wasm type crosses into the data plane (D3).
3. **`routing` is policy, not transport.** It reads `catalog` facts (names, aliases, prices)
   and returns the ordered chain of targets; it never sees bytes, wire formats or attempt
   outcomes. The caller (`ingress`) drives the attempts (D56).
4. **The wasm boundary is opaque JSON envelopes, with one exception**: the realtime surface
   carries OpenAI Realtime event JSON verbatim (D58). No other wire format crosses.
5. **Every client request is handed to `telemetry`** — one `requests` row per client
   operation that reaches a provider or runs a catalog tool, one `request_attempts` row per
   attempt (D68; realtime: per attempted target, D100); a full `telemetry_queue` drops the
   record and counts/logs it (D55, D89).
6. **`store` is the only module that touches SQLite** (D55). Writes go through it from
   `control` (operator configuration), `telemetry` (append-only, async) and `catalog`
   (derived rows and the FTS index); boot provisioning calls `control`.
7. **The router is transparent** (D16, D60, D88, D103, D129, D140): no policy validation,
   no rewriting; it parses only what routing and translation need (`model`, the surface's
   fields, tool calls when resolving), preserves unknown **top-level** client fields in
   `extensions` and re-emits them on the response to that request (the response always
   encodes into the client's wire format; nested unknowns are dropped), merges catalog
   entries into a chat request's `tools` per `[tools] merge` (D88, D140), prepends the
   configured system-prompt instruction as the first system message (D129), enforces the
   opt-in spend cap before upstream (D141), and returns the provider's error or success
   translated into the client's wire format.
8. **The MCP surface is a peer of the HTTP API** (D27): tool calls resolve through `catalog`
   and go to `provider_host`; admin tools call `control`; `search_tool` reads `catalog`.
   Standardized models are not MCP tools in v1 (D74).
9. **`provider_host` owns invocation lifecycles** — deadlines, cancellation, CPU/memory
   budgets, and nested `call-plugin` invocations (declared dependency only, catalog
   entry/model checked, depth 8, dependency sandbox, nested attempt on the caller's
   request, D148); `ingress` owns the failover and tool-resolution loops (D56, D59, D61).
10. **Plugin modules never touch SQLite or the managed directory outside `/data`**; their
    only host capabilities are the WIT `host-api` imports and WASI clocks/random plus the
    single filesystem preopen (D57, D85).

## Components

- **`crates/oauth` (`atomic-router-oauth`)** (D271): host-managed OAuth manager —
  `discovery` (PRM RFC 9728 → AS metadata RFC 8414/OIDC, issuer + S256 checks), `register`
  (DCR RFC 7591), `pkce` (S256, state, flow id), `flow` (callback parser, authorize URL,
  client auth, token/device responses), `manager` (`OauthManager`: `status`, `start`,
  `complete_callback`/`complete_redirect_url`, `disconnect`, `startup_prune`,
  `OauthTokens::resolve` with single-flight refresh + rotation), `opener`
  (`BrowserOpener` via `open`, `ATOMIC_ROUTER_NO_BROWSER=1`), `config` (descriptor `oauth`
  block). Host ops live in `crates/control/src/oauth.rs` (ops 36–39) and the callback
  route `GET /oauth/callback` in `crates/admin-ui/src/lib.rs`.

| Component | Owns | Never does |
| --- | --- | --- |
| `ingress` | data-plane listeners and the route table (D76), wire-format detection, request id, system-prompt injection (D129), the attempt loop and wire/content commit points with keepalive (D56, D248), the tool-resolution loop (D61) and configurable catalog tool merge (D88, D140, D205, `X-Atomic-Router-Merged-Tools` header), spend-budget enforcement (model validated first, D203) and `/v1/models` pricing/aliases/`surface` filter (D141, D142, D202), error encoding with provider attribution (D67, D203), `/healthz`/`/readyz`, opt-in tokens/rate limit (`rate_limited` + `Retry-After`, D136, D203)/CORS | provider calls directly, policy, business logic |
| `mcp` | the MCP server (revision 2026-07-28, Streamable HTTP, `/mcp/` alias, `GET` 405 `Allow: POST` D204): `tools/list` (search_tool first, admin, catalog, D204)/`tools/call` for opaque entries (qualified names, priced-first candidates, D201), `search_tool` OR/prefix + priced-first (D70, D204), admin tools (D63), skills (D41), `instructions` (D47), the `Host` allowlist (D135), the MCP reveal gate (D135), `/healthz`/`/readyz` (D136) | bytes, wire formats, translation |
| `routing` | `plan(surface, model_name)` → aliases applied, ordered target chain by `sort_price` (D62, D72, D91) | bytes, wire formats, attempt outcomes, I/O |
| `translation` | Switchyard codecs: wire format ↔ normalized JSON (D75); error mapping (D67); tool-call extraction/injection; `inject_system_prompt` (D129); catalog merge modes/matching (stopword-filtered, D140, D205) and prompt-token estimate (D140); `extensions` (D60, D88, D103) | network, policy, wasm |
| `provider_host` | wasm lifecycle, `describe`/`install`/`sync`/`invoke`, nested `call-plugin` (D148), streams, realtime sessions, deadlines and cancellation (D59), sandbox and budgets (D31), settings snapshots (D73, D102) incl. the injected `oauth` token (D270); `pool.rs`: bounded `WasmCache`/`ComponentCache` LRUs, single-flight off-thread `compile_async`, Wasmtime precompiled cache under `<managed_dir>/cache/wasmtime`, optional pooling allocator, `cache_stats` (D267, D269) | wire formats, routing policy |
| `catalog` | models by canonical name with chain data and aliases (D18, D72, D187 — alias set/remove renames rows and merges/splits chains in the same transaction); entries (tools, media), skills, setting descriptors; `described_at` and `sort_price` writes (D86); the FTS5 search index (D70); refresh (admin + lazy) and the background catalog sync loop (TTL, `sync()` + `describe()` + ingest, single flight, setting-change wake, keyless no-op, D147, D184, D185) | serving requests, routing policy |
| `control` | the 39 operator operations over `/api/v1/admin` and the MCP admin tools, generated from one annotated Rust function each (D37, D63), including `admin_connect_info` (`GET /api/v1/admin/connect`, D190, D231); recursive dependency resolution on install and the remove guard (`force`, 409 `dependents`, D148); sync on refresh and settings wake (D147, D185), `missing_settings`/`models_count`/`entries_count` on `Plugin` (D184); effective plugin status in list/get and boot module self-heal (D198); records filters/counts/CSV and budget expose (D141); constant-time REST admin bearer token with live rotation (D69, D79, D136); `admin op` audit lines (D136); ops metrics (`/metrics` text, readiness, budget gauges, cache/pool gauges) (D136, D141, D269); recomputes `sort_price` on price edits (D86); modules `registries.rs` (index parse/sync, ops 30–35, `StoreRegistryIndex`), `plugin_updates.rs` (update loop, ops 26–29, `RegistryIndex` trait) and `oauth.rs` (ops 36–39, callback); install source grammar + actionable errors (D263, D264) | the data path |
| `oauth` | (`crates/oauth`) host-managed OAuth manager (D271): discovery (RFC 9728 → RFC 8414/OIDC, issuer + S256 checks), DCR (RFC 7591), PKCE S256 + state + `iss` validation, authorization-code/device-code/client-credentials flows, token endpoint client auth, single-flight refresh with rotation persisted, revocation, browser opener (`open`, `ATOMIC_ROUTER_NO_BROWSER=1`), startup prune | wire formats, routing |
| `admin_ui` | the embedded admin SPA (`ui/dist`, `include_dir!`, D131) with the v0.5 IA, Connect tabs, Discover/updates/OAuth controls, root-portaled popovers and docs-link map (D275–D277), the admin-listener dispatch `/api/v1/admin/*` → `control`, `GET /oauth/callback` (D271), any committed `ui/dist` file then everything else → the SPA with its cache headers (D132, D256), and the unauthenticated `/healthz`, `/readyz`, `/metrics` routes (D136) | API logic, data |
| `telemetry` | `requests` + `request_attempts` in `store` (D68), cost computation (D62), retention, async writer, hourly analytics rollup upserts in the insert transaction (D251) | blocking a request |
| `update` | GitHub release check, target-triple asset match, minisign Ed25519 verification, staged download + `--version` check, apply/restart (exit 75 vs `execv`), crash-loop guard, `updates/state.json`, post-update default-plugin refresh (`DEFAULT_PROVIDER_ASSETS` = aimlapi only, D247, D260) | the data path |
| `config` | the boot settings file — TOML at `~/.atomic-router/config.toml` or `--config <path>` (D45, D71), read once at start: listen addresses, database path, managed directory, default plugins (aimlapi only, D249), `[registries]` (`default`, `sync_interval_s`, D261), `[oauth]` (D271), timeouts (D248, `registry_sync_ms` D261), limits (incl. rate limit and spend budget, D136/D141, and the scale keys `wasm_bytes_cache_mib`, `component_cache_max`, `component_cache_bytes_mib`, `precompiled_cache`, `precompiled_cache_mib`, `descriptor_sweep_interval_s`, `catalog_sync_concurrency`, `wasm_pooling`, D267–D269), `[tools] merge` (D140), `[telemetry]` retention + analytics rollups (D251; usage telemetry planned, D255), `[update]` (D247, `plugin_check_interval_s` D265), refresh interval, system-prompt injection (D129), `[mcp]` allowlist/reveal (D135), `[auth]`/`[cors]` (D136) | owning runtime state |
| `store` | the single SQLite writer connection, schema and migrations (incl. 0005 analytics rollups, 0006 timeout_ms, 0007 registries, 0008 plugin updates, 0009 OAuth, 0010 descriptor snapshot; `user_version = 10`), the read-only analytics reader connection — plugins, settings, models, entries, skills, aliases, requests, request_attempts, rollups, FTS, registries, plugin updates, OAuth grant/flow/config (D20, D24, D55, D251, D261, D265, D268, D271); state files mode 0600 (D135, D199); aggregate metrics query (D136) | business logic |

Shipped provider modules: `crates/provider-aimlapi` is the only provider crate in this
repository (guest `crates/provider-sdk` + `test-plugin`/`test-dep-plugin` fixtures stay);
the other eight (`openrouter`, `fal`, `monid`, `hirebase`, `atomic-mail`,
`atomic-mail-agentic`, `jev`, `jobs`) live in the default registry repo
`aimlapi/atomic-router-plugins` (D260–D262, D273), whose `crates/registry-gen` generates
`registry.json` and `registry.schema.json`. All are wasm components outside the binary;
every call reaches them through `provider_host`'s generic `invoke`, and they hold no other
edge. `scripts/e2e-smoke.sh` + `scripts/e2e_smoke_stub.py` drive the built binary against
a stdlib loopback stub (D274).
