# atomic-router — Vision

> The target picture, consolidated 2026-12-21 from decisions D1–D50. The normative design is
> the diagrams in [`spec/`](../spec/README.md); the reasoning is in
> [`decisions.md`](./decisions.md); the gaps are in [`spec/open-questions.md`](../spec/open-questions.md).

## 1. The one idea

**One local binary that every agent talks to, and that talks to everything an agent needs.**

atomic-router is an **MCP server with a handful of protocols implemented first-class**. Where a
spec exists, the router speaks it exactly as a standardised API; everything else the world
offers is exposed to agents as **MCP tools**. Providers are **WebAssembly plugins** — installed
from a GitHub release or a local file — that carry their whole connector and declare what they
expose: models, tools, prices, the settings they need.

## 2. The problem

- **Agents speak incompatible formats.** OpenAI Chat Completions, OpenAI Responses, Anthropic
  Messages, realtime sockets, media endpoints. Every app and CLI picks one; every provider
  implements one or two.
- **Gateways are LLM-first and server-shaped.** LiteLLM, Bifrost, TensorZero, OrcaRouter-Lite
  mediate chat completions; providers are code inside the gateway — adding one means a PR, a
  release, an upgrade. Tools, media, realtime and decision models are afterthoughts.
- **No spec → invented endpoints.** Media models and tools have no API standard, so gateways
  grow one endpoint per thing and stop scaling.
- **Local work lacks a local control point.** A developer running coding agents on one machine
  wants one endpoint holding their keys and history, prompts never leaving the machine — and
  wants to extend it without forking a Python monolith.

## 3. What atomic-router is

- **Rust, one binary, local, one developer.** Three listeners — data plane, MCP plane, admin
  API — one SQLite database, one Wasmtime host (D1, D10, D46).
- **Two faces to agents (D26, D27).**
  - **Standardised APIs**, the spec adopted exactly: LLM chat (OpenAI Chat Completions, OpenAI
    Responses, Anthropic Messages — Switchyard), realtime (**OpenAI Realtime** — one protocol
    for every provider, adapted inside the module, D42/D44), decision models (Typesafe
    Decisions API), TTS/STT (OpenAI audio), embeddings (OpenAI embeddings), and a
    `/v1/models`-compatible listing so agents fetch every model name themselves (D36).
  - **An MCP server** (Streamable HTTP, D32): MCP tools for everything without a spec — media
    models, tools — and for the standardised models too; a `search_tool` that finds among
    billions; admin tools; and skills.
- **Opaque where there is no spec (D26, D30).** Media and tools are routed opaquely,
  unvalidated, single request in → single response out; the provider module encapsulates every
  multi-step exchange. A module's manifest (name, description, `input_schema`) is the MCP tool
  definition.
- **Providers are WebAssembly plugins (D3, D23, D29, D31, D40).** The module is the whole
  connector; installed from a GitHub release asset by id (`github:org/repo:tag:asset`) or from
  a local `.wasm` file; one installed version per plugin; an install hook and a private data
  directory; isolated hard in Wasmtime (default-deny, per-request host allowlist, epoch CPU
  budget, memory limit).
- **Same-name models form a price-sorted fallback chain (D14, D18, D22).** Model names are
  bare (`claude-sonnet-5.5`); the catalog maps a name to every provider that serves it, sorted
  cheapest first (prices come from the modules); fail over at the first error or timeout; the
  operator can alias a misnamed model.
- **A transparent pipe (D16).** No validation beyond what routing needs, no rewriting; the
  provider's answer — error or success — is what the client gets.
- **Zero-setup clients (D15).** The router owns the provider keys its modules declare; a
  client points at the router with any key its protocol requires; every model and tool is
  discoverable.
- **One live SQLite database (D20, D24).** State and settings together; changing a value
  hot-swaps it. A TOML boot settings file (D33, D45) holds only what is needed to start —
  listen addresses, database path, the plugins installed by default (D43).
- **The router edits itself (D27, D37).** Every admin operation is one annotated Rust function
  from which a macro generates both the REST route (`/api/v1/admin`) and the MCP admin tool —
  parity by construction.
- **A skill store (D41, D47).** Agent Skills (`SKILL.md`) over the standard MCP Skills
  extension — the router's own and the ones plugins bundle — with the MCP `instructions` field
  nudging every agent to read them.
- **Any agent, any protocol, any model (D52).** The point of translation: Claude Code on
  Anthropic Messages can talk to DeepSeek through Switchyard — a client's wire format never
  limits which model is reachable.
- **Pricing is the plugin's (D53).** A provider plugin creates the table of its models with the
  pricing shape it needs — tokens in/out/cached, native tool calls, modalities, resolution,
  seconds, references… — writes the defaults to the router's database so the user can edit
  them (a personal discount), and exposes prices so usage cost is computed correctly.
- **Docs live with the code (D51).** Decisions are ADRs, unknowns are a ledger, research is
  dated — and the layered diagrams under `spec/` are a best-effort reading aid, always kept
  up to date.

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
        media["Media models<br/>image · video · audio · speech"]
        tools["Tool services<br/>search · scraping · email · …"]
    end

    agents -->|"standardised APIs"| router
    apps -->|"standardised APIs"| router
    agents -->|"MCP"| router
    mcpa -->|"MCP"| router
    human -->|"admin HTTP API · MCP admin tools"| router
    router -->|"provider's own wire"| llm
    router --> decision
    router --> rt
    router --> media
    router --> tools
```

The same picture as the normative system-context layer:
[`spec/L0-context.md`](../spec/L0-context.md).

### Illustrative journeys (target state)

- **An agent asks for a completion.** Claude Code sends an Anthropic Messages request; the
  router decodes it with Switchyard, picks the cheapest provider serving the named model, asks
  the provider module for the completion in the normalized model, and encodes the stream back
  into Anthropic Messages.
- **An agent looks around.** It lists `/v1/models` (every model name), calls
  `search_tool("screen recorder")` over MCP, and gets back the tools that fit.
- **Someone adds a provider.** `github:acme/router-plugin:v1.2:acme.wasm` installed — the
  module's models, tools and skills appear in the catalog; no rebuild of the router.
- **Two providers serve the same model name.** The router builds a fallback chain, cheapest
  first. If one provider misnames the model, the operator sets the alias and it joins the
  chain (D18, D22).
- **A model returns a tool call.** The router runs the catalog tool and feeds the result back
  (priority: client tools → router catalog → provider tools, D35).
- **A client opens a realtime session.** It speaks OpenAI Realtime; the module adapts Gemini
  Live behind it (D42, D44).
- **An agent edits the router.** `install_plugin`, `set_setting`, `set_alias` … are MCP admin
  tools — the same operations as `/api/v1/admin` (D37).
- **An agent reads a skill.** The MCP `instructions` told it the router's own skills exist;
  it loads one with `resources/read` (D41, D47).

## 5. Pillars

1. **Single binary, local.** One artifact, one developer's machine (D1, D10).
2. **Providers are wasm — and only providers.** No other plugin kind; sandboxed by default
   (D3, D23, D31).
3. **Two faces: standardised APIs and an MCP server.** Specs adopted exactly where they exist;
   MCP everywhere else (D26, D27).
4. **Opaque where no spec exists.** No invented dialects; single in, single out; the module
   encapsulates the rest (D26, D30).
5. **A transparent pipe.** The router routes; the provider decides (D16).
6. **Zero-setup, everything discoverable.** Router-owned keys; any client key; `/v1/models`;
   MCP tool search; skills (D15, D36, D28, D41).
7. **Plugins from GitHub releases or a local file, isolated hard.** (D29, D31, D40).
8. **Infinite scale.** Millions of plugins, billions of tools, and a search that finds the
   right one (D27, D28, D29).
9. **Docs live with the code.** ADRs, dated research, vision, architecture — with diagrams as
   a best-effort reading aid kept current (D51).

## 6. Where it sits — and what it is not

- **Not a hosted gateway / SaaS.** Local-first: one developer, one machine, one process (D10).
- **Not an agent framework.** It routes and translates; it does not run agents.
- **Not an SDK.** Clients keep talking their own wire to a local endpoint.
- **Not a model provider.** It has no models of its own; it has providers.
- **Not a mount of LiteLLM.** No Python, no provider code in-tree.

## 7. Design principles

- **Write it down.** Decisions as ADRs, unknowns in the ledger, docs kept true; diagrams are a
  best-effort reading aid (D51).
- **Unknown ≠ undesigned.** Unknowns are drawn as `TBD` and numbered in the ledger.
- **The boundary is the normalized model.** Clients speak their wire format; provider modules
  get the normalized model or an opaque payload; only the router knows translation exists.
- **A transparent pipe.** No validation, no rewriting, no schema the router must learn (D16).
- **One owner per concern.** `translation` owns Switchyard; `provider_host` owns Wasmtime;
  `store` owns the database; `control` is the only writer.
- **Append, never rewrite.** Decisions and research are append-only; changes supersede.
- **No dead abstraction.** A layer earns its place in the diagram or it is removed.

## 8. Open questions

The whole gap list lives in [`spec/open-questions.md`](../spec/open-questions.md): 26 open
questions at the time of this consolidation, from the SQLite schema to default port numbers.
