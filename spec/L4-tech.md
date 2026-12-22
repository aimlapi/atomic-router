# L4 — Tech and data

Facts the layers above rely on: wire formats, shapes, storage, versions. Status: `decided`
(an ADR exists) · `tentative` (provisional, not yet contentious) · `open` (Q in ledger).

## Wire formats (via Switchyard)

| Format | Inbound (clients) | Outbound (providers) |
| --- | --- | --- |
| OpenAI Chat Completions | yes | yes |
| OpenAI Responses | yes | yes |
| Anthropic Messages | yes | yes |
| Amazon Bedrock Converse | yes | yes |

Source: `switchyard-translation` (research [switchyard](../docs/research/2026-12-21-switchyard.md)).
Whether "bedrock converse" is a client-facing format or only an outbound one is Q8.

## Surfaces (D26, D27)

Two faces to agents: **standardised APIs** (first-class routes, the spec adopted exactly) and
the **MCP server** (everything non-standard, the standardised models too, and router admin).

| Surface | Spec | Exposure |
| --- | --- | --- |
| LLM chat | OpenAI Chat Completions · OpenAI Responses · Anthropic Messages | standardised API (Switchyard) |
| Real-time | **OpenAI Realtime** — the single client-facing realtime protocol; the provider module adapts its native family (Gemini Live, GPT-Live) into it | standardised API (WebSocket) — D42, D44 |
| Decision models | Typesafe Decisions API (System One): `state` + typed `questions` → `choice`, `confidence`, `probabilities` | standardised API (`POST /v1/decisions`) |
| TTS / STT | OpenAI audio spec | standardised API |
| Embeddings | OpenAI embeddings API (`/v1/embeddings`); a provider module's embedding model or a small local model (lazily downloaded) | standardised API (D36) |
| Media (video, images, sound) | none — **opaque** | MCP tools: single request in → single response out; the module encapsulates multi-step |
| Tools | none — **opaque** | MCP tools: manifest + run (D21), exposed as an MCP tool |
| Standardised models | — | also exposed as MCP tools; all names listed via OpenAI `/v1/models`-compatible listing (D36) |
| Router administration | — | MCP tools, feature parity with the admin HTTP API |
| Tool search | `search_tool(query)`: full-text (SQLite FTS5 / BM25) + semantic (Vamana graph index — the improved HNSW) over tool definitions and provider text | MCP tool |
| Skills | Agent Skills (`SKILL.md` + files) served through the MCP Skills extension — `io.modelcontextprotocol/skills`, SEP-2640 Final: `skills/list`, `skills/get`, `resources/read` (`skill://…`); the router bundles a small set and the MCP `instructions` field points agents at them | MCP surface (D41, D47) |
| MCP transport | Streamable HTTP (JSON-RPC 2.0) on the loopback, one endpoint | decided (D32); tool naming open — Q53 |

## Shapes

| Shape | Definition | Status |
| --- | --- | --- |
| Model id | bare name (e.g. `claude-sonnet-5.5`); one name may be served by several providers | decided (D14) |
| Request validation | none in the router beyond what routing needs (the model name); the provider answers error or success | decided (D16) |
| Admin API | local HTTP surface for every operator action — no CLI; REST under `/api/v1/admin` (plugins, settings, aliases, models, tools, records) | decided (D19, D34, D37) |
| Listeners | three: data plane, MCP plane, admin API — each its own listener and port | decided (D46); default ports open — Q67 |
| Admin parity | each admin operation is an annotated Rust function; one macro generates both the REST route and the MCP admin tool | decided (D37) |
| Extensibility | only provider modules are wasm; routing, translation, telemetry are built-in | decided (D23) |
| Provider descriptor | models, tools, capabilities, prices (per surface), credentials and settings it needs | decided (D15, D18, D24, D26); value shape open — Q40 |
| Provider invoke | `invoke(surface, model, payload)` — one generic, opaque entry point | decided (D26) |
| Client credentials | any key the client's protocol requires (or a default); no router-issued keys | decided (D15) |
| Discovery | model listing + tool catalog expose ALL accumulated models and tools | decided (D15) |
| LLM call | `LlmRequest` in → `LlmResponseStream` out — Switchyard normalized payload | decided (D13, D26) |
| Decision call | `state` + typed `questions` in → `choice`, `confidence`, `probabilities` out | decided (D11, D13) |
| Tool run | manifest input in → result or async handle out | decided (D21) |
| Realtime session | the module receives the OpenAI Realtime session + a stream of client events and returns OpenAI Realtime events — it speaks the provider's native protocol inside | decided (D44) |
| Tool resolution | always on; the router executes tool calls that resolve to its catalog and feeds the results back; priority: client's tools → router's catalog → provider's own tools | decided (D21, D35); loop limits open — Q56 |
| Request record | model, provider, wire format, status, latency, tokens, cost, error — no content; one row per request; read via the admin API | decided (D25) |
| Routing policy | fallback chain across the providers that serve the same model name, **sorted by price by default** (prices come from the provider module), possibly re-ordered when reliability drops; fail over on the first error or timeout, no retries, one configurable default timeout; operator aliases for misnamed models | decided (D18, D22); reliability re-ordering open — Q37; timeout value open — Q38 |
| Provider model table | each provider module creates the table of models it serves, with its pricing shape | decided (D18, D53) |
| Pricing | plugin-defined per model and kind — LLM: in/out/cached tokens, native tool calls, modalities; media: resolution, seconds, quality, references…; defaults written to the database, user-editable; exposed to the router for usage cost | decided (D53) |
| Tool search | `search_tool(query)` — hybrid: full-text (SQLite FTS5 / BM25) + semantic (Vamana / DiskANN graph index over embeddings) on tool definitions and provider text | decided (D28); embeddings: configurable, local (lazy download) or a provider module's embedding model (D36, D50); ranking merge open — Q48 |
| Embedding model | configurable in the boot config (model + source); default: a small open embedding model from Hugging Face, fetched at first need, cached in the managed directory | decided (D36, D50) |
| Opaque call | manifest `name`, `description`, `input_schema` (JSON Schema → the MCP tool's `inputSchema`); JSON input (binary via URL or base64) → JSON/text output as MCP content | decided (D30); manifest details open — Q50 |
| Plugin id | `github:<org>/<repo>:<release-tag>:<release-asset-name>` — a release asset that must be a compiled `.wasm` component; one release can carry several plugins; or a local `.wasm` file (D40) | decided (D31, D40) |
| Plugin uniqueness | one installed version per plugin — a second version cannot be installed | decided (D39) |
| Plugin data dir | a per-plugin directory under the router's managed directory | decided (D48) |
| Bundled skills | a small set of `SKILL.md` skills shipped by the router; the MCP `instructions` field tells agents to read them first | decided (D47); the initial set open — Q68 |
| List refresh | on demand only: install/reinstall, an admin refresh call, or a lazy miss | decided (D49); lazy mechanics open — Q70 |
| MCP tool name | `<org>_<repo>__<asset>__<tool>` | decided (D39) |
| Local plugin | a `.wasm` file installed into a managed directory + a DB record; the module's `install` hook is called once (initialize local data, check the connection); each plugin gets a private data directory under the managed directory | decided (D40, D48); hook contract open — Q69 |
| Wasm isolation | default-deny WASI, per-request outbound-host allowlist, epoch preemption with a per-invocation CPU budget (structured abort kind), per-instance memory limit | decided (D31); numbers and host declaration open — Q52 |

## Storage

One local SQLite database holds everything (D20, D24): providers, provider keys and settings
(declared by the modules — D15), aliases, records. Configuration is dynamic — changing a value
in the database hot-swaps it. No config files for configuration; they may only declare defaults.

| What | Where | Status |
| --- | --- | --- |
| Providers · keys · settings · aliases · records | the SQLite database | decided (D20, D24) |
| Boot settings | TOML at `~/.atomic-router/config.toml`, overridable by `--config <path>` (the binary's only argument); read once at start; holds listen addresses, database path, the plugins installed by default. Its **default state lives in the router's repository**, so the default plugin list is transparent for contributors | decided (D33, D43, D45) |
| Schema | TBD | open — Q39 |
| A module's declared value (name, type, required, default) | TBD | open — Q40 |

## Stack

| Piece | Choice | Status |
| --- | --- | --- |
| Deployment shape | local daemon, one developer, one machine | decided (D10) |
| Database | SQLite | decided (D24) |
| Language | Rust, edition 2024 | decided (D1) |
| Async runtime | Tokio | tentative |
| HTTP server | Axum over Hyper | tentative |
| Wasm host | `wasmtime` 52 + `wasmtime-wasi` 52 (WASI 0.3 async) | decided (D3) |
| Wasm tooling | `wit-bindgen` 0.64, `cargo-component` 0.21 | decided (D3) |
| Wasm boundary | one generic opaque `invoke(surface, model, payload)`; normalized model is the payload for standardised surfaces | decided (D13, D26) |
| Formats + routing | `switchyard-libsy` / `-protocol` / `-translation` 0.5.x | decided (D2) |
| Serialization | serde / serde_json | tentative |

Version policy: pin exact `wasmtime` and `switchyard-*` versions; bump deliberately.
