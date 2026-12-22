# L0 — Context

Who talks to atomic-router, and what it talks to. C4 *system context* level.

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
        rt["Real-time models<br/>OpenAI Realtime · Gemini Live · Grok Live"]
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

## Annotations

- **Two faces to agents (D26, D27).** *Standardised APIs* — LLM chat (OpenAI Chat Completions,
  OpenAI Responses, Anthropic Messages — exactly, via Switchyard), realtime (OpenAI Realtime
  first; Gemini Live, Grok Live), decisions (Typesafe Decisions API), TTS/STT (OpenAI audio
  spec), embeddings (OpenAI embeddings API — D36). *An MCP server* — everything without a
  spec (media, tools) and the standardised models too, as MCP tools. The router is an MCP
  server with a handful of protocols implemented first-class.
- **Every model is listable (D36).** All model names — LLMs and embedding models — are served
  through an OpenAI `/v1/models`-compatible listing (or the equivalent standard), so an agent
  pointed at the router fetches the model list itself.
- **Opaque where there is no spec.** Media (video, images, sound) and tools have no spec and
  none is invented: routed opaquely, unvalidated, single request in → single response out.
  The provider module encapsulates any multi-step conversation (upload, ids, polls).
- **Infinite scalability (D27, D28, D29).** Provider modules are wasm plugins installable
  from git repos — anyone can publish one, millions can be installed, exposing billions of
  tools. The MCP's `search_tool` (hybrid full-text + semantic search) makes them findable.
- **The router edits itself over MCP (D27).** MCP tools control configuration, fallback
  chains and everything else, with feature parity with the admin HTTP API.
- **The router is a skill store (D41).** Agent Skills — the router's own and the ones
  provider plugins bundle — are served over MCP through the standard Skills extension
  (`io.modelcontextprotocol/skills`): `skills/list`, `skills/get`, `resources/read`. The
  router bundles a small set of its own; the MCP `instructions` field points agents at them
  (D47).
- **Plugins come from git repos (D29).** A provider module is installed from a git repository.
- **The router is the only place formats meet.** Translation exists only here; every provider
  is reached in its own wire.
- **Coding agents are the first-class client** (Claude Code, Codex, Cursor, OpenCode, …).
- **Zero-setup clients (D15).** Any key the protocol requires (or a default) is accepted; the
  router owns the provider keys its modules declare and spends them on the client's behalf;
  an agent pointed here picks up **all** models and tools.
- **One developer, one workstation (D10).** A local daemon for a single operator on the machine
  where the agents run. The operator's doors: the local admin HTTP API (D19) and the MCP admin
  tools (D27).
- **Upstream surfaces** — semantics from aimlapi
  ([research](../docs/research/2026-12-21-aimlapi-surface-map.md)), D11–D12:
  - **Decision models** — System One-style models answering typed questions with calibrated
    probabilities (`choice`, `confidence`, `probabilities`); the standardised decisions API
    exposes them. The router never uses them to route (D17).
  - **Tools** — catalog + run: a manifest (function-callable name, description, JSON-Schema
    `input_schema`, `sync|async`, pricing), exposed as MCP tools (D27); the router can also
    resolve a model's tool calls itself (D21).
  - **Real-time models** — the client-facing realtime API is **OpenAI Realtime** (WebSocket);
    other families (Gemini Live, GPT-Live) are adapted into it behind the scenes (D42).
  - **Media models** — image, video, audio, speech: no spec, opaque (D26).
