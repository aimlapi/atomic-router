# atomic-router — Architecture

*Target-state design, 2026-12-21. It is incomplete by construction: the gaps are tracked in
[`spec/open-questions.md`](../spec/open-questions.md).*

**The diagrams in [`spec/`](../spec/README.md) are normative.** This document is the prose that
explains them; if the two disagree, the diagram is intent and the prose is a bug.

## 0. The shape in one sentence

One process on one developer's machine (D10), with **two faces to agents** — the
**standardised APIs** (data plane) and an **MCP server** — a **control plane** that the
operator drives, and a **provider host** that runs WebAssembly provider modules; **passthrough
first**, and **Switchyard** as the only translator (D26, D27).

## 1. Layers

| Layer | File | Answers |
| --- | --- | --- |
| L0 context | [`spec/L0-context.md`](../spec/L0-context.md) | Who talks to the router, and what it talks to. |
| L1 containers | [`spec/L1-containers.md`](../spec/L1-containers.md) | What runs: the process, its planes, wasm modules, local state. |
| L2 components | [`spec/L2-components.md`](../spec/L2-components.md) | The modules inside the binary, their edges, and their invariants. |
| L3 flows | [`spec/L3-flows/`](../spec/L3-flows/README.md) | One sequence diagram per flow. |
| L4 tech | [`spec/L4-tech.md`](../spec/L4-tech.md) | Data shapes, formats, storage, versions. |

## 2. Containers (L1)

- **`atomic-router`** — one binary, one process. Contains the standardised-API data plane,
  the MCP server, the control plane, the provider host (Wasmtime), and the local state it
  reads and writes.
- **Provider modules** — `*.wasm` components, one per provider, loaded into the provider host.
  A module is the whole connector: auth, request building, streaming, error mapping; and it
  declares what it offers — models, tools, capabilities, prices, the settings it needs.
- **Clients** — coding agents, apps, SDKs. They speak a standardised API to the data plane or
  MCP over Streamable HTTP to the MCP server (D32). Two faces (D26, D27): the spec adopted
  exactly where one exists; everything else — media, tools, the standardised models too,
  router admin — as MCP tools.
- **Upstream providers** — reached by the provider modules in the provider's own wire format.
- **Local state** — one local SQLite database (D20, D24): providers, keys, settings, aliases,
  records.

## 3. Components and invariants (L2)

| Component | Owns | Never does |
| --- | --- | --- |
| `ingress` | standardised API listeners, wire-format detection, request identity; accepts any key (D15) | provider calls, translation, policy, validation |
| `mcp` | the MCP server: MCP tools for media, tools and standardised models; tool search; router-admin tools with HTTP-API parity (D27) | bytes, formats |
| `routing` | walks the price-sorted fallback chain for the named model; fails over on the first error or timeout, no retries (D18, D22) | bytes, formats |
| `translation` | Switchyard codecs: client wire format ↔ normalized request/stream | network, policy, wasm |
| `provider_host` | wasm lifecycle, calls, streams, timeouts; all Wasmtime types | API-format parsing, policy |
| `catalog` | models by bare name, each with a fallback chain across the providers that serve it, plus operator aliases (D18); tools, capabilities, prices; exposed whole to clients (D15, D27) | serving requests |
| `control` | operator operations over the local admin HTTP API (`/api/v1/admin`) and the MCP admin tools (D19, D27, D34, D37): install a provider, search tools, logs, fallback chains, model tables, settings, aliases, records. One macro generates both surfaces | the data path |
| `telemetry` | one record per request in `store`: model, provider, wire format, status, latency, tokens, cost, error — no content; read via the admin API (D25) | blocking a request |
| `config` | boot settings from flags/env: listen addresses, database path; optional defaults files | owning runtime state |
| `store` | the local SQLite database — providers, keys, settings, aliases, records (D20, D24) | business logic |

Model ids are bare names (D14): `catalog` maps a name to every provider module that serves
it, and `routing` chooses among them.

Invariants — the boundaries that must not leak:

1. **Only `translation` imports Switchyard.** An upgrade touches one module.
2. **Only `provider_host` imports Wasmtime.** No wasm type crosses into the data plane.
3. **`routing` is policy, not transport.** It reads `catalog` facts and returns a target; it
   never sees bytes or wire formats.
4. **No wire format crosses the wasm boundary.** A provider module receives one generic opaque
   `invoke(surface, model, payload)` and returns an opaque result or stream (D13, D26).
5. **Every request ends in `telemetry`** — passthrough included.
6. **The router is transparent.** It validates nothing beyond what routing needs, rewrites
   nothing, and returns the provider module's answer — error or success — as it is (D16).
7. **The MCP surface is a peer of the HTTP API (D27).** Its tool calls resolve through
   `catalog` and go to `provider_host`; its model tools go through `routing`; its admin tools
   call `control`.

Diagram: [`spec/L2-components.md`](../spec/L2-components.md).

## 4. The provider model

A provider module is a WebAssembly component typed by a WIT world the router defines (D3) —
one generic `describe()` + `invoke(surface, model, payload)` with an opaque payload (D26). It
is the connector, and it is the catalog entry — and it is the **only** extension point:
routing, translation and telemetry are built-in code (D23).

- **Declares**: the models it offers, the tools it exposes, the capabilities and the prices,
  each opaque entry's manifest (name, description, JSON-Schema `input_schema`), and the
  settings it needs (keys included). `catalog` is built from these declarations. It declares
  no wire formats — a module never sees one (D13). An installed module has an `install` hook
  (called once) and a private data directory (D48).
- **Invoked**: `invoke(surface, model, payload)` — one generic entry, opaque payload. For the
  standardised surfaces the payload is the normalized model (Switchyard's `LlmRequest` /
  `LlmResponseStream` for chat); for opaque surfaces it is whatever the module defines (D26).
- **Sandboxed (D31)**: default-deny WASI; outbound HTTP only through the host's capability,
  gated per request by a per-provider host allowlist; a per-invocation CPU budget on
  Wasmtime epochs that aborts with a structured kind; a per-instance memory limit; no
  filesystem preopens.
- **Open**: the exact WIT world and how streams cross — Q25.

## 5. Request lifecycle (LLM)

Target sequence ([full diagram](../spec/L3-flows/llm-chat-request.md)):

1. A client sends a request in its native format to `ingress`.
2. `ingress` detects the wire format; any key the protocol requires is accepted (D15).
3. `routing` reads `catalog` for the fallback chain of the requested model name — every
   provider that serves it, cheapest first, possibly re-ordered by reliability — and takes
   the first (D18, D22).
4. `translation` decodes the client's wire format into the normalized request (Switchyard).
5. `provider_host` invokes the provider module with the normalized request; the module calls
   the provider in its own wire format and returns a normalized `LlmResponseStream`.
6. `translation` encodes the normalized stream back into the client's wire format.
7. `telemetry` records the exchange.

Model naming/addressing, the routing policy vocabulary, retries and fallbacks are open
(Q8, Q2, Q19).

## 6. Surfaces — two faces to agents (D26, D27)

**Standardised APIs** — the spec adopted exactly, first-class routes:
LLM chat (OpenAI Chat Completions, OpenAI Responses, Anthropic Messages — Switchyard);
realtime (OpenAI Realtime first; Gemini Live, Grok Live); decision models (Typesafe Decisions
API); TTS/STT (OpenAI audio spec); embeddings (OpenAI embeddings API, D36). All model names
are listable through an OpenAI `/v1/models`-compatible listing so agents fetch them (D36).

**The MCP server** — everything without a spec, plus the standardised models too, as MCP
tools: media models, tools, and router-admin tools with feature parity with the admin HTTP
API. Tool search makes thousands of tools findable.

**Opaque** — media and tools have no spec and none is invented: routed opaquely, unvalidated,
single request in → single response out; the provider module encapsulates multi-step.

| Surface | Face | Status |
| --- | --- | --- |
| LLM chat | standardised API | flow drawn |
| Decision models | standardised API `/v1/decisions`; not used to route | D11, D17 |
| TTS / STT | standardised API (OpenAI audio) | no flow yet |
| Realtime | standardised API (WebSocket): the client-facing protocol is OpenAI Realtime; other families (Gemini Live, GPT-Live) are adapted inside the provider module (D42, D44) | flow drawn |
| Media | opaque → MCP tools | no flow yet — Q43 |
| Tools | opaque → MCP tools; router-side tool resolution, always on, priority client > catalog > provider (D21, D35) | flows drawn |
| Router admin | MCP tools (parity with the admin HTTP API) | flow drawn — Q44 |
| Skills | Agent Skills over the MCP Skills extension (`skills/list`, `resources/read`) — router-bundled + provider-bundled; MCP `instructions` nudges agents to the router's own (D41, D47) | flow drawn |

The semantics of the surfaces come from aimlapi
([research](./research/2026-12-21-aimlapi-surface-map.md)); the exposure is D26/D27. Every
surface rides the same ingress/mcp → routing → provider_host pipe; what is still open is the
shape of each flow, not whether it gets its own subsystem.

## 7. State and configuration

- **One local SQLite database holds everything** (D20, D24): providers, provider keys and
  settings, aliases, records.
- **All configuration lives in the database and is dynamic** (D24): a module declares the
  values it needs; the operator sets them in SQLite; a change hot-swaps without a restart.
  There are no config files for configuration — files, if any, only declare defaults.
- `control` writes; `store` is the only module that touches the database; `config` reads boot
  settings — TOML at `~/.atomic-router/config.toml` or `--config <path>` (D33, D45); its default
  state lives in the repo. The schema is still open (Q39).

## 8. Failure, observability, security

- **Failure semantics** — fail over immediately: any upstream error or timeout moves to the
  next provider in the price-sorted chain; no retries within a provider; one configurable
  default timeout (D22). If the whole chain fails, the last provider's own answer is returned
  as it is (D16).
- **Observability** — every request writes one record to the SQLite database (D25): model,
  provider, wire format, status, latency, tokens, cost (from the provider module's prices),
  error. No prompt or response content. Read through the admin API.
- **Security** — provider modules run sandboxed in the host with default-deny capabilities
  (D3). The router owns the provider keys its modules declare and uses them on the client's
  behalf; the loopback listener accepts any key the protocol requires (D15). Where the key
  values live is open (Q6).

## 9. Tech stack

| Piece | Choice | Status |
| --- | --- | --- |
| Language | Rust, edition 2024 | decided (D1) |
| Async runtime | Tokio | assumed |
| HTTP server | Axum over Hyper | provisional |
| Wasm host | `wasmtime` 52 + `wasmtime-wasi` 52 (WASI 0.3, async) | decided (D3) |
| Wasm tooling | `wit-bindgen` 0.64, `cargo-component` 0.21 | decided (D3) |
| API formats + routing | `switchyard-libsy` / `-protocol` / `-translation` 0.5.x | decided (D2) |
| Serialization | serde / serde_json | assumed |

Version policy: pin exact versions for `wasmtime` and `switchyard-*`; bump deliberately.

## 10. Deliberately not designed yet

Everything in [`spec/open-questions.md`](../spec/open-questions.md). That file is the backlog
of the design: the interview closes it top-down, and each answer lands in the owning diagram.
