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
        rt["Real-time models<br/>OpenAI Realtime · Gemini Live · GPT-Live"]
        media["Media models<br/>image · video · audio · OCR"]
        tools["Tool services<br/>search · scraping · email · …"]
    end

    agents -->|"standardized APIs"| router
    apps -->|"standardized APIs"| router
    agents -->|"MCP"| router
    mcpa -->|"MCP"| router
    human -->|"admin UI · admin HTTP API · MCP admin tools"| router
    router -->|"provider's own wire"| llm
    router --> decision
    router --> rt
    router --> media
    router --> tools
```

## Annotations

- **Two faces to agents (D26, D27).** *Standardized APIs* — LLM chat (OpenAI Chat Completions,
  OpenAI Responses, Anthropic Messages — exactly, via Switchyard), realtime (OpenAI Realtime —
  one client-facing protocol; Gemini Live and GPT-Live are adapted inside the module, D42/D44),
  decisions (Typesafe Decisions API), audio TTS/STT (OpenAI audio spec), embeddings (OpenAI
  embeddings API), images (OpenAI Images shim over a media entry, D143), and `/v1/models`
  (D36). *An MCP server* — everything without a spec (media, tools), `search_tool` (results
  carry `price`/`sort_price`, D143), admin tools and skills. Standardized models are not MCP tools in v1
  (D74). The router is an MCP server with a small set of standardized APIs implemented first-class.
- **Every model is listable (D36).** All canonical model names — LLMs, realtime, decisions,
  audio, embeddings — are served through a `/v1/models`-compatible listing (OpenAI shape, or
  Anthropic shape iff the request carries the `anthropic-version` or `x-api-key` header —
  presence, any value), so an agent pointed at the router fetches the model list itself
  (D76, D120).
- **Opaque where there is no spec.** Media (image, video, music/audio, OCR) and tools have no
  spec and none is invented: routed opaquely, unvalidated, synchronous single request in →
  single response out. The provider module encapsulates any multi-step conversation (upload,
  ids, polls) (D26, D66).
- **Scale without a fixed endpoint list (D27, D28, D29).** Provider modules are wasm plugins
  installable from GitHub releases, plugin registries (`registry:<id>`, D261–D263) or a local file; anyone can publish one and every plugin
  multiplies what an agent can do. The MCP `search_tool` (SQLite FTS5 full-text in v1, D70)
  makes them findable.
- **The router edits itself over MCP (D27, D37, D63).** 40 MCP admin tools (`admin_*`) control
  configuration, models, prices, aliases and everything else, with feature parity with the
  admin HTTP API (fallback chains are derived from same-name model rows and `sort_price`,
  not a separate admin resource).
- **The router is a skill store (D41).** Agent Skills — the router's own four (`atomic-router`, `atomic-router-plugins`,
  `atomic-router-security`, `add-a-plugin`; D65, D153) and the ones provider plugins bundle —
  are served over MCP through the
  standard Skills extension (`io.modelcontextprotocol/skills`, SEP-2640): `skills/list`,
  `skills/get`, `resources/read`. The MCP `instructions` field points agents at them (D47).
- **Plugin sources (D29, D31, D40).** A GitHub release asset (`github:org/repo:tag:asset`) or
  a local `.wasm` file (`local:<stem>`); one installed version per plugin (D39).
- **The router is the only place formats meet.** Translation exists only here; every provider
  is reached in its own wire.
- **Coding agents are the first-class client** (Claude Code, Codex, Cursor, OpenCode, …).
- **Zero-setup clients (D15).** Any key the protocol requires (or a default) is accepted; the
  router owns the provider keys its modules declare and spends them on the client's behalf;
  an agent pointed here picks up **all** models and tools.
- **One developer, one workstation (D10).** A local daemon for a single operator on the machine
  where the agents run. The operator's doors: the embedded admin UI SPA (D131, D132), the local
  admin HTTP API (D19) and the MCP admin tools (D27); the REST admin API needs the bearer token
  from `<managed_dir>/admin.token` (D69, D79); the MCP admin tools are any-key unless `[mcp] require_token = true` (D211).
- **Upstream surfaces** — semantics from aimlapi
  ([research](../docs/research/2026-12-21-aimlapi-surface-map.md)), D11–D12:
  - **Decision models** — System One-style models answering typed questions with calibrated
    probabilities (`choice`, `confidence`, `probabilities`); the standardized decisions API
    exposes them. The router never uses them to route (D17).
  - **Tools** — catalog + run: a manifest (function-callable name, description, JSON-Schema
    `input_schema`, `tags`, `price`), exposed as MCP tools (D27, D66); the router can also
    resolve a model's tool calls itself (D21, D61).
  - **Real-time models** — the client-facing realtime API is **OpenAI Realtime** (WebSocket);
    Gemini Live and GPT-Live are adapted into it inside the module (D42, D44, D58).
  - **Media models** — image, video, music/audio, OCR: no spec, opaque (D26).
  - **Audio (TTS/STT)** — standardized OpenAI audio routes, not opaque media (D76).
