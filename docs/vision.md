# atomic-router — Vision

> The target picture, first consolidated 2026-12-21 from decisions D1–D50 and updated
> 2026-12-23 to D1–D95. The record is [`architecture.md`](./architecture.md),
> [`decisions.md`](./decisions.md) and the shapes in [`spec/`](../spec/README.md); the
> Mermaid diagrams are a best-effort reading aid kept up to date (D51); the gap ledger is
> closed (Q1–Q80).

## 1. The one idea

**One local binary that every agent talks to, and that talks to everything an agent needs.**

atomic-router is an **MCP server with a small set of standardized APIs implemented first-class**. Where a
spec exists, the router speaks it exactly as a standardized API; everything else the world
offers is exposed to agents as **MCP tools**. Providers are **WebAssembly plugins** — installed
from a GitHub release or a local file — that carry their whole connector and declare what they
expose: models, tools, skills, prices, the settings they need.

## 2. The problem

- **Agents speak incompatible formats.** OpenAI Chat Completions, OpenAI Responses, Anthropic
  Messages, realtime sockets, media endpoints. Clients and providers each support a subset;
  the router is the one place where formats meet (D2, D52).
- **Existing routers are chat-centric gateways.** LiteLLM (a Python gateway and SDK), Bifrost
  (a Go gateway), TensorZero (a Rust LLMOps platform) and OrcaRouter-Lite (a macOS spend
  control app) mediate chat completions through one canonical, usually OpenAI-compatible,
  shape. Provider connectors are code inside each gateway — adding one is a PR and a release
  — and tools are MCP bolted on, while media, realtime and decision models are not
  first-class surfaces ([research](./research/2026-12-21-llm-router-prior-art.md)).
- **No spec → invented endpoints.** Media models and tools have no API standard, so gateways
  add one endpoint per thing and the tool list grows without a discovery surface.
- **Local work lacks a local control point.** A developer running coding agents on one machine
  wants one endpoint holding their keys and their usage records — keys and metadata stay on
  the machine; prompts go only to the provider being called (D25) — and wants to extend it
  with a plugin rather than provider code in-tree (research: LiteLLM is Python; TensorZero
  ships a gateway plus a UI stack).

## 3. What atomic-router is

The normative detail lives in [`architecture.md`](./architecture.md); this is the picture.

- **Rust, one binary, local, one developer.** Three loopback listeners — data plane, MCP
  plane, admin API — one SQLite database, one Wasmtime host (D1, D10, D46).
- **Two faces to agents (D26, D27).** **Standardized APIs**, the spec adopted exactly: LLM
  chat (OpenAI Chat Completions, OpenAI Responses, Anthropic Messages), realtime (OpenAI
  Realtime — one protocol for every provider, adapted inside the module, D42/D44), decision
  models (Typesafe Decisions API with a `model` field, D92), audio TTS/STT (OpenAI audio),
  embeddings (OpenAI embeddings), and a `/v1/models` listing so agents fetch every model
  name themselves (D36). **An MCP server** (Streamable HTTP, revision 2026-07-28, D32/D75):
  MCP tools for everything without a spec — media models and tools — a `search_tool` over
  them, admin tools, and skills.
- **Opaque where there is no spec (D26, D30, D66).** Media and tools are routed opaquely,
  unvalidated, single request in → single response out; the provider module encapsulates
  every multi-step exchange. A module's manifest (name, description, `input_schema`) becomes
  the MCP tool definition under its registered composite name (D64).
- **Plugins are WebAssembly modules (D3, D23, D29, D31, D40).** The module is the whole
  connector; installed from a GitHub release asset (`github:org/repo:tag:asset`) or a local
  `.wasm` file; one installed version per plugin; an install hook and a private data
  directory; strongly isolated in Wasmtime (default-deny WASI, host allowlist, CPU budget,
  memory limit).
- **Same-name models form a price-sorted fallback chain (D14, D18, D22, D62).** Model names
  are bare (`claude-sonnet-5.5`); the catalog maps a (surface, name) to every plugin that
  serves it, sorted by `sort_price`, cheapest first (prices come from the modules' rate
  rules, editable by the operator); fail over at the first error or timeout before the
  response starts; the operator can alias a misnamed model.
- **A transparent pipe (D16, D60, D88).** No policy validation, no rewriting; the provider's
  answer — error or success — is what the client gets, in the client's wire format; unknown
  top-level fields survive a same-format round trip in `extensions`; the router's only
  request addition is merging catalog entries into a chat request's `tools` (D88).
- **Zero-setup clients (D15).** The router owns the provider keys its modules declare; a
  client points at the router with any key its protocol requires; every model and tool is
  discoverable.
- **One live SQLite database (D20, D24).** State and settings together; changing a value
  hot-swaps it. A TOML boot settings file (D33, D45) holds only what is needed to start:
  listen addresses, database path, managed directory, default plugins, timeouts, limits,
  telemetry retention.
- **The router edits itself (D27, D37).** Every admin operation is one annotated Rust
  function from which a macro generates both the REST route (`/api/v1/admin`, bearer token)
  and the MCP admin tool — parity by construction; 19 operations in v1.
- **A skill store (D41, D47).** Agent Skills (`SKILL.md`) over the standard MCP Skills
  extension — the router's own two and the ones plugins bundle — with the MCP `instructions`
  field pointing every agent at them.
- **Any agent, any supported protocol, any model (D52).** The point of translation: Claude
  Code on Anthropic Messages can talk to DeepSeek through Switchyard (D52).
- **Pricing is the plugin's (D53, D62).** A plugin declares its prices as rate rules over
  usage measures — tokens in/out/cached, native tool calls, modalities; seconds, images,
  calls for media — the router stores the defaults so the user can edit them (a personal
  discount), and computes usage cost from them.
- **Docs live with the code (D51).** Decisions are ADRs, unknowns are a ledger (closed),
  research is dated — and the layered diagrams under `spec/` are a best-effort reading aid,
  always kept up to date.

## 4. Target picture

```mermaid
flowchart LR
    subgraph actors["Actors"]
        agents["Coding agents<br/>Claude Code · Codex · Cursor"]
        apps["Apps and SDKs<br/>any OpenAI or Anthropic client"]
        mcpa["MCP clients"]
        human["Operator"]
    end

    router["atomic-router<br/>local · single binary"]

    subgraph upstream["Upstream providers"]
        llm["LLM APIs<br/>chat · responses · messages"]
        decision["Decision models<br/>Typesafe decisions API"]
        rt["Real-time models<br/>OpenAI Realtime · Gemini Live · GPT-Live"]
        media["Media models<br/>image · video · audio · OCR"]
        tools["Tool services<br/>search · scraping · email · …"]
    end

    agents -->|"standardized APIs"| router
    apps -->|"standardized APIs"| router
    agents -->|"MCP"| router
    mcpa -->|"MCP"| router
    human -->|"admin HTTP API · MCP admin tools"| router
    router -->|"provider's own wire"| llm
    router --> decision
    router --> rt
    router --> media
    router --> tools
```

The same picture, as the best-effort system-context layer:
[`spec/L0-context.md`](../spec/L0-context.md).

### Illustrative journeys (target state)

- **An agent asks for a completion.** Claude Code sends an Anthropic Messages request; the
  router decodes it with Switchyard, picks the first target of the price-sorted chain for
  the named model, asks the plugin's module for the completion in the normalized model, and
  encodes the stream back into Anthropic Messages.
- **An agent looks around.** It lists `/v1/models` (every model name), calls
  `search_tool("screen recorder")` over MCP, and gets back the tools that fit.
- **Someone adds a plugin.** `github:acme/router-plugin:v1.2:acme.wasm` installed — the
  module's models, tools and skills appear in the catalog; no rebuild of the router.
- **Two plugins serve the same model name.** The router builds a fallback chain, cheapest
  first. If one plugin misnames the model, the operator sets the alias and it joins the
  chain (D18, D22).
- **A model returns a tool call.** The router runs the catalog tool (priority: client tools →
  router catalog → provider tools, D35), feeds the result back and keeps the stream going.
- **A client opens a realtime session.** It speaks OpenAI Realtime; the module adapts Gemini
  Live behind it (D42, D44).
- **An app classifies something.** It posts `state` and a typed choice question to
  `/v1/decisions`; the decision model answers `choice`, `confidence`, `probabilities` (D11, D17).
- **An app embeds or transcribes.** It calls `/v1/embeddings` or `/v1/audio/transcriptions`;
  a provider module that declares an embedding or audio model answers in the OpenAI shape (D36).
- **An agent edits the router.** `admin_plugins_install`, `admin_settings_set`,
  `admin_aliases_set` … are MCP admin tools — the same 19 operations as `/api/v1/admin` (D37,
  D63).
- **An agent reads a skill.** The MCP `instructions` told it the router's own skills exist;
  it loads one with `skills/get` and `resources/read` (D41, D47).

## 5. Pillars

1. **Single binary, local.** One artifact, one developer's machine (D1, D10).
2. **Plugins are wasm modules — the only extension kind.** Sandboxed by default (D3, D23,
   D31).
3. **Two faces: standardized APIs and an MCP server.** Specs adopted exactly where they exist;
   MCP everywhere else (D26, D27).
4. **Opaque where no spec exists.** No invented dialects; single in, single out; the module
   encapsulates the rest (D26, D30).
5. **A transparent pipe.** The router routes; the provider decides (D16).
6. **Zero-setup, everything discoverable.** Router-owned keys; any client key; `/v1/models`;
   MCP `search_tool`; skills (D15, D36, D70, D41).
7. **Plugins from GitHub releases or a local file, strongly isolated.** (D29, D31, D40).
8. **Scale without a fixed endpoint list.** Plugins add tools and media without a fixed
   endpoint list; `search_tool` searches them (FTS5 in v1, D27, D28, D70).
9. **Docs live with the code.** ADRs, dated research, vision, architecture — with diagrams as
   a best-effort reading aid kept current (D51).

## 6. Where it sits — and what it is not

- **Not a hosted gateway / SaaS.** Local-first: one developer, one machine, one process (D10).
- **Not an agent framework.** It routes and translates; it does not run agents.
- **Not an SDK.** Clients keep talking their own wire to a local endpoint.
- **Not a model provider.** It serves models through provider modules; it runs no model of its
  own (D70: even the embedding model is a provider module's).
- **Not a LiteLLM wrapper or port.** No Python, no provider code in-tree; providers are wasm
  plugins (D1, D3).

## 7. Design principles

- **Write it down.** Decisions as ADRs, unknowns in the ledger, docs kept true; diagrams are a
  best-effort reading aid (D51).
- **The boundary is the normalized model.** Clients speak their wire format; provider modules
  get the normalized JSON model or an opaque payload; only the router knows translation exists.
- **A transparent pipe.** No policy validation, no rewriting, no schema the router must learn
  (D16, D60).
- **One owner per concern.** `translation` owns Switchyard; `provider_host` owns Wasmtime;
  `store` owns the database and is the only module that touches it; `control`, `telemetry`
  and `catalog` write through `store` (D55).
- **Append, never rewrite.** Decisions and research are append-only; changes supersede.
- **No dead abstraction.** A layer earns its place in the diagram or it is removed.

## 8. Open questions

None. The gap ledger [`spec/open-questions.md`](../spec/open-questions.md) closed on
2026-12-23: Q1–Q80 are all answered, each pointing at the ADR or spec section that carries
the answer. New gaps become new numbered rows there.
