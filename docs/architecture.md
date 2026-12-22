# atomic-router — Architecture

*Target-state design, 2026-12-21. It is incomplete by construction: the gaps are tracked in
[`spec/open-questions.md`](../spec/open-questions.md).*

**The diagrams in [`spec/`](../spec/README.md) are normative.** This document is the prose that
explains them; if the two disagree, the diagram is intent and the prose is a bug.

## 0. The shape in one sentence

One process on one developer's machine (D10), with three planes — a **data plane** that speaks
every client's native format, a **control plane** that the operator drives, and a **provider
host** that runs WebAssembly provider modules — with **passthrough first** and **Switchyard**
as the only translator.

## 1. Layers

| Layer | File | Answers |
| --- | --- | --- |
| L0 context | [`spec/L0-context.md`](../spec/L0-context.md) | Who talks to the router, and what it talks to. |
| L1 containers | [`spec/L1-containers.md`](../spec/L1-containers.md) | What runs: the process, its planes, wasm modules, local state. |
| L2 components | [`spec/L2-components.md`](../spec/L2-components.md) | The modules inside the binary, their edges, and their invariants. |
| L3 flows | [`spec/L3-flows/`](../spec/L3-flows/README.md) | One sequence diagram per flow. |
| L4 tech | [`spec/L4-tech.md`](../spec/L4-tech.md) | Data shapes, formats, storage, versions. |

## 2. Containers (L1)

- **`atomic-router`** — one binary, one process. Contains the data plane, the control plane,
  the provider host (Wasmtime), and the local state it reads and writes.
- **Provider modules** — `*.wasm` components, one per provider, loaded into the provider host.
  A module is the whole connector: auth, request building, streaming, error mapping; and it
  declares what it offers — models, tools, capabilities, prices.
- **Clients** — coding agents, apps, SDKs. They speak a native API format to the router's
  data plane and never see a router-specific protocol.
- **Upstream providers** — reached by the provider modules in the provider's own wire format.
- **Local state** — one local SQLite database (D20, D24): providers, keys, settings, aliases,
  records.

## 3. Components and invariants (L2)

| Component | Owns | Never does |
| --- | --- | --- |
| `ingress` | client listeners, client auth, wire-format detection, request identity | provider calls, translation, policy |
| `routing` | walks the price-sorted fallback chain for the named model; fails over on the first error or timeout, no retries (D18, D22) | bytes, formats |
| `translation` | Switchyard codecs: client wire format ↔ normalized request/stream | network, policy, wasm |
| `provider_host` | wasm lifecycle, calls, streams, timeouts; all Wasmtime types | API-format parsing, policy |
| `catalog` | models by bare name, each with a fallback chain across the providers that serve it, plus operator aliases (D18); tools, capabilities, prices | serving requests |
| `control` | operator operations over the local admin HTTP API: providers, keys, catalog, aliases, records | the data path |
| `telemetry` | request records, cost, traces | blocking a request |
| `config` | boot settings from flags/env: listen addresses, database path | owning runtime state |
| `store` | the local SQLite database — providers, keys, settings, aliases, records (D20, D24) | business logic |

Model ids are bare names (D14): `catalog` maps a name to every provider module that serves
it, and `routing` chooses among them.

Invariants — the boundaries that must not leak:

1. **Only `translation` imports Switchyard.** An upgrade touches one module.
2. **Only `provider_host` imports Wasmtime.** No wasm type crosses into the data plane.
3. **`routing` is policy, not transport.** It reads `catalog` facts and returns a target; it
   never sees bytes or wire formats.
4. **No wire format crosses the wasm boundary.** Provider modules receive the normalized
   request and return a normalized stream (D13).
5. **Every request ends in `telemetry`** — passthrough included.
6. **The router is transparent.** It validates nothing beyond what routing needs, rewrites
   nothing, and returns the provider module's answer — error or success — as it is (D16).

Diagram: [`spec/L2-components.md`](../spec/L2-components.md).

## 4. The provider model

A provider module is a WebAssembly component typed by a WIT world the router defines
(D3). It is the connector, and it is the catalog entry — and it is the **only** extension
point: routing, translation and telemetry are built-in code (D23).

- **Declares**: the models it offers, the tools it exposes, the capabilities and the prices,
  and the settings it needs (keys included). `catalog` is built from these declarations. It
  declares no wire formats — a module never sees one (D13).
- **Invoked**: the router hands it the normalized request — Switchyard's `LlmRequest` for
  chat, typed equivalents for the other surfaces — together with credentials, and receives a
  normalized stream (`LlmResponseStream` for chat).
- **Sandboxed**: it reaches the network only through the capability granted by the host
  (`wasi:http`); it sees only the configuration routed to it.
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

## 6. Surfaces and modalities

| Surface | What the router does | Status |
| --- | --- | --- |
| **LLM chat** | routes + translates/passes through chat completions, responses, messages; streams | core, flow drawn |
| **Decision models** | System One models (`state` + typed `questions` → `choice`, `confidence`, `probabilities`): a client surface like any other model — the router does not use them to route | D11, D17 |
| **Tools** | catalog + run surface: manifest (function-callable name, description, JSON-Schema `input_schema`, `execution: sync\|async`, pricing), definitions per function-calling dialect, runs; the router also resolves a model's tool calls itself (run by name, feed the result back) | D12, D21; flows drawn |
| **Media models** | images (generate/edit), video (submit → poll), audio, TTS, STT, embeddings, OCR | D12; flow not drawn |
| **Realtime models** | WebSocket sessions relayed in the provider's own protocol at SDK-derived paths | D12; flow not drawn |

The semantics of all five come from aimlapi
([research](./research/2026-12-21-aimlapi-surface-map.md)). All five ride the **same**
ingress → routing → provider_host pipe; what is still open is the shape of each flow, not
whether it gets its own subsystem.

## 7. State and configuration

- **One local SQLite database holds everything** (D20, D24): providers, provider keys and
  settings, aliases, records.
- **All configuration lives in the database and is dynamic** (D24): a module declares the
  values it needs; the operator sets them in SQLite; a change hot-swaps without a restart.
  There are no config files for configuration — files, if any, only declare defaults.
- `control` writes; `store` is the only module that touches the database; `config` reads boot
  settings (flags/env — Q32). The schema is still open (Q39).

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
