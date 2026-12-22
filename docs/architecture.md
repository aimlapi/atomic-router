# atomic-router — Architecture

*Consolidated 2026-12-21 from decisions D1–D53. The `spec/` layers and diagrams are a
best-effort reading aid kept up to date (D51); this document and
[`decisions.md`](./decisions.md) are the record.*

## 0. The shape in one sentence

One process on one developer's machine (D10): **three listeners** — the standardised-API data
plane, the MCP plane, the admin API (D46) — one **SQLite** database (D20, D24) and one
**Wasmtime** host for provider plugins (D3); **two faces to agents** — standardised APIs and
an MCP server (D26, D27).

## 1. Layers (the reading aid)

| Layer | File | Answers |
| --- | --- | --- |
| L0 context | [`spec/L0-context.md`](../spec/L0-context.md) | Who talks to the router, and what it talks to. |
| L1 containers | [`spec/L1-containers.md`](../spec/L1-containers.md) | What runs: the process, its planes, plugins, local state. |
| L2 components | [`spec/L2-components.md`](../spec/L2-components.md) | The modules inside the binary, their edges and invariants. |
| L3 flows | [`spec/L3-flows/`](../spec/L3-flows/README.md) | One sequence diagram per flow. |
| L4 tech | [`spec/L4-tech.md`](../spec/L4-tech.md) | Surface table, shapes, storage, versions. |

## 2. Context (L0)

Coding agents and SDK clients speak **standardised APIs** or **MCP** to the router; the
operator uses the **admin HTTP API** or the **MCP admin tools**; upstream providers are reached
in their own wire format through provider modules. No router-specific protocol is required of
any client. Diagram: [`spec/L0-context.md`](../spec/L0-context.md).

## 3. Containers (L1)

- **`atomic-router`** — one binary, one process. Three listeners: the **data plane**
  (standardised APIs), the **MCP plane** (Streamable HTTP, D32) and the **admin API** (REST
  under `/api/v1/admin`, D34, D37) (D46). Inside: the provider host (Wasmtime), the SQLite
  database, the boot settings.
- **Provider modules (plugins)** — `*.wasm` components, one per provider. A plugin is the
  whole connector and the catalog entry, and the **only** extension point (D23).
- **Clients** — coding agents, apps, MCP clients; all over the loopback, any key accepted
  (D15).
- **Upstream providers** — reached by the modules in the provider's own wire format.
- **Local state** — one SQLite database (D20, D24): providers, keys, settings, aliases,
  records.

## 4. Components and invariants (L2)

| Component | Owns | Never does |
| --- | --- | --- |
| `ingress` | standardised API listeners (data plane), wire-format detection, request identity; accepts any key (D15) | provider calls, translation, policy, validation |
| `mcp` | the MCP plane (Streamable HTTP, D32): MCP tools (media, tools, standardised models), `search_tool` (D28), admin tools (D37), skills (D41), `instructions` (D47) | bytes, formats |
| `routing` | walks the price-sorted fallback chain for the named model; fails over on the first error or timeout, no retries (D18, D22) | bytes, formats |
| `translation` | Switchyard codecs: client wire format ↔ normalized request/stream | network, policy, wasm |
| `provider_host` | wasm lifecycle, the generic opaque `invoke`, streams, timeouts; sandbox (D31); supplies the settings a module declares from `store` (D24) | wire formats, policy |
| `catalog` | models by bare name with a fallback chain and aliases (D18); tools, capabilities, prices; skill entries; the tool search index (D28) | serving requests |
| `control` | operator operations over `/api/v1/admin` and the MCP admin tools, generated from one annotated Rust function per operation (D37): plugins, settings, aliases, catalog, records | the data path |
| `telemetry` | one record per request in `store`: model, provider, wire format, status, latency, tokens, cost, error — no content (D25) | blocking a request |
| `config` | the boot settings file, read once at start (D33, D45) | owning runtime state |
| `store` | the local SQLite database — providers, keys, settings, aliases, records (D20, D24) | business logic |

Invariants — the boundaries that must not leak:

1. **Only `translation` imports Switchyard.** It decodes client wire formats into the
   normalized model and encodes normalized streams back (D2). The wasm boundary is one generic
   opaque `invoke` (D26).
2. **Only `provider_host` imports Wasmtime.** No wasm type crosses into the data plane (D3).
3. **`routing` is policy, not transport.** It reads `catalog` facts and returns a target; it
   never sees bytes or wire formats.
4. **No wire format crosses the wasm boundary.** A provider module receives one opaque
   `invoke(surface, model, payload)` and returns an opaque result or stream (D13, D26).
5. **Every request is recorded by `telemetry`.**
6. **`control` is the only writer of the database**; `config` only reads boot settings;
   `store` is the only module that touches the database.
7. **The router is transparent.** It checks nothing it does not need to route, rewrites
   nothing, and returns the provider module's answer — error or success — as it is (D16).
8. **The MCP surface is a peer of the HTTP API (D27).** Tool calls resolve through `catalog`
   and go to `provider_host`; model tools go through `routing`; admin tools call `control`.

Diagram: [`spec/L2-components.md`](../spec/L2-components.md).

## 5. Provider modules — the plugin contract

### 5.1 The boundary

A module is a WebAssembly component typed by a WIT world the router defines (D3). It exports
**`describe()`** and **one generic `invoke(surface, model, payload)`** with an opaque payload
(D26) — no per-surface WIT interface, so any kind of thing can be connected. For the
standardised surfaces the payload is the normalized model (Switchyard `LlmRequest` /
`LlmResponseStream` for chat, D13, D26); for opaque surfaces it is whatever the module
defines. No wire format ever crosses the boundary.

### 5.2 What a module declares

The models it offers (per surface), the tools it exposes, capabilities and prices, each
opaque entry's manifest (name, description, JSON-Schema `input_schema` — the MCP tool
definition, D30), and the settings it needs, keys included (D15, D18, D24, D26, D30).
`catalog` is built from these declarations.

### 5.3 Installing a plugin

- **Ids.** `github:<org>/<repo>:<release-tag>:<release-asset-name>` — the router fetches that
  GitHub release asset, which must be a compiled `.wasm` component (D31). One release can
  carry several plugins (several assets). A plugin can also be a **local `.wasm` file**
  (D40).
- **Install = copy + record + hook.** The wasm is copied into a managed directory, a record
  is left in the database, and the module's **`install` hook** is called once to initialize
  local data and check the connection (D48). Each plugin gets a **private data directory**
  under the managed directory (D48).
- **One installed version per plugin** (D39). Updating/replacing is re-install.
- **Tool names** are `<org>_<repo>__<asset>__<tool>` — no collisions across millions of
  plugins (D39).
- **Refresh is on demand only** (D49): on install, on an admin refresh call, or lazily on a
  lookup miss.

### 5.4 Sandbox

Default-deny WASI (no ambient authority, no filesystem preopens); outbound HTTP only through
the host capability, gated per request by a per-provider host allowlist; a per-invocation CPU
budget on Wasmtime epochs that aborts with a structured kind; a per-instance memory limit
(D31).

## 6. Surfaces — two faces to agents (D26, D27)

### 6.1 Standardised APIs (the spec adopted exactly)

| Surface | Spec |
| --- | --- |
| LLM chat | OpenAI Chat Completions · OpenAI Responses · Anthropic Messages (Switchyard, D2) |
| Realtime | **OpenAI Realtime** — one client-facing protocol; the module adapts Gemini Live / GPT-Live (D42, D44) |
| Decision models | Typesafe Decisions API (System One: `state` + typed `questions` → `choice`, `confidence`, `probabilities`) — a surface only, never a judge (D11, D17) |
| TTS / STT | OpenAI audio spec |
| Embeddings | OpenAI embeddings API; the model is configurable — default a small open model from Hugging Face fetched at first need, or a provider module's (D36, D50) |
| Models | `/v1/models`-compatible listing: every model name, so agents fetch the list (D36) |

### 6.2 Opaque surfaces (no spec → MCP tools)

Media (image, video, audio, speech) and tools have no spec and none is invented (D26): routed
opaquely, unvalidated, **single request in → single response out**; the provider module
encapsulates every multi-step exchange (uploads, ids, polls). The module's manifest becomes
the MCP tool definition (D30).

### 6.3 The MCP server (Streamable HTTP, D32)

- **MCP tools** for everything non-standard and for the standardised models too (D27).
- **`search_tool(query)`** — hybrid search: full-text (SQLite FTS5 / BM25) + semantic
  (Vamana / DiskANN graph index — the improved HNSW) over tool definitions and provider text
  (D28). Thousands of plugins, billions of tools: search is the scale mechanism.
- **Admin tools** — every admin operation as an MCP tool, generated with its REST route from
  the same annotated Rust function (D37).
- **Skills** — Agent Skills (`SKILL.md`) over the MCP Skills extension
  (`io.modelcontextprotocol/skills`, SEP-2640): `skills/list`, `skills/get`,
  `resources/read` (D41). The router bundles a small set of its own and serves provider-bundled
  skills; the MCP `instructions` field points agents at the router's own (D47).

## 7. Routing, models, tools

- **Bare model names** (D14): `catalog` maps a name to every provider module that serves it.
- **Fallback chain** (D18), **sorted by price** by default — prices come from the plugin's
  model table and are editable in the database (D53); may re-arrange when reliability drops
  (D18, D22). **Fail over immediately**: any upstream error or timeout moves to the next
  provider; no retries; one configurable default timeout (D22). Operators can **alias** a
  misnamed model into its chain (D18).
- **Tool resolution is always on** (D35) with priority **client tools → router catalog →
  provider tools**; the router runs catalog tools itself and feeds the result back into the
  tool call (D21).
- **Transparency** (D16): the router reads only what routing needs (the model name) and
  returns whatever the provider answers.

## 8. Flows (L3)

| Flow | File |
| --- | --- |
| LLM chat request | [`llm-chat-request.md`](../spec/L3-flows/llm-chat-request.md) |
| Realtime session | [`realtime-session.md`](../spec/L3-flows/realtime-session.md) |
| Provider load | [`provider-load.md`](../spec/L3-flows/provider-load.md) |
| Catalog discovery (models) | [`catalog-discovery.md`](../spec/L3-flows/catalog-discovery.md) |
| MCP tool call (search → call → opaque invoke) | [`mcp-tool-call.md`](../spec/L3-flows/mcp-tool-call.md) |
| MCP admin tools | [`mcp-admin.md`](../spec/L3-flows/mcp-admin.md) |
| Skills over MCP | [`mcp-skills.md`](../spec/L3-flows/mcp-skills.md) |
| Router-side tool resolution | [`tool-resolution.md`](../spec/L3-flows/tool-resolution.md) |

## 9. State and configuration

- **One SQLite database holds everything** (D20, D24): providers, keys, settings, aliases,
  records; plus the tool search index.
- **Settings are dynamic** (D24): a module declares the values it needs, the operator sets
  them in the database, a change hot-swaps without a restart. No config files for
  configuration.
- **Boot settings**: TOML at `~/.atomic-router/config.toml`, overridable by `--config <path>`
  (D45) — read once at start: listen addresses, database path, the plugins installed by
  default (D43). Its default state lives in the repository.
- **Prices** (D53): a plugin creates its model table with the pricing shape it needs and
  writes default prices into the database; the operator can edit them. LLMs charge in/out/
  cached tokens, native tool calls and modalities; media by resolution, seconds, quality,
  references…
- **Request records** (D25): one row per request — model, provider, wire format, status,
  latency, tokens, cost, error; no prompt or response content.

## 10. Administration

- **Admin API**: REST resources under `/api/v1/admin` (plugins, settings, aliases, models,
  tools, records) — D34, D37. **No CLI** (D19); the prefix leaves room for a web UI later.
- **Parity by construction** (D37): one annotated Rust function → both the REST route and the
  MCP admin tool.
- **Three listeners** (D46): data plane, MCP plane, admin API.

## 11. Failure, observability, security

- **Failure**: fail over immediately through the price-sorted chain; no retries; one default
  timeout (D22). If the whole chain fails, the last provider's answer is returned as it is
  (D16).
- **Observability**: one request record per request in SQLite (D25), read via the admin API.
- **Security**: modules are sandboxed (D31); the loopback accepts any key the protocol
  requires (D15); the router owns the provider keys its modules declare (D15) and the settings
  live in the local database (D24).

## 12. Tech stack

| Piece | Choice | Status |
| --- | --- | --- |
| Language | Rust, edition 2024 | decided (D1) |
| Async runtime | Tokio | assumed |
| HTTP server | Axum over Hyper | provisional |
| Wasm host | `wasmtime` 52 + `wasmtime-wasi` 52 (WASI 0.3, async) | decided (D3) |
| Wasm tooling | `wit-bindgen` 0.64, `cargo-component` 0.21 | decided (D3) |
| API formats | `switchyard-libsy` / `-protocol` / `-translation` 0.5.x | decided (D2) |
| Database | SQLite | decided (D24) |
| Tool search | SQLite FTS5 + Vamana (DiskANN) graph index; embeddings configurable | decided (D28, D50) |
| Realtime | OpenAI Realtime face, module-side adaptation | decided (D42, D44) |
| Serialization | serde / serde_json | assumed |

Version policy: pin exact `wasmtime` and `switchyard-*` versions; bump deliberately.

## 13. Still open

26 questions in [`spec/open-questions.md`](../spec/open-questions.md): default ports (Q67),
the SQLite schema (Q39), the initial bundled skills (Q68), the admin operation list (Q59),
budgets (Q41), caching (Q18), concurrency (Q17), the MVP order (Q11) and the rest of the long
tail.
