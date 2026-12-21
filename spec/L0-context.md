# L0 — Context

Who talks to atomic-router, and what it talks to. C4 *system context* level.

```mermaid
flowchart LR
    subgraph actors["Actors"]
        agents["Coding agents<br/>Claude Code · Codex · Cursor"]
        apps["Apps and SDKs<br/>any OpenAI or Anthropic client"]
        human["Operator"]
    end

    router["atomic-router<br/>local · single binary"]

    subgraph upstream["Upstream providers"]
        llm["LLM APIs<br/>chat · responses · messages"]
        decision["Decision models<br/>System One · /v1/decisions"]
        media["Media models<br/>image · video · audio · speech · OCR"]
        rt["Real-time models<br/>OpenAI Realtime · GPT-Live · Gemini Live"]
        tools["Tool services<br/>catalog · run · runs"]
    end

    agents -->|"its native API format"| router
    apps -->|"its native API format"| router
    human -->|"configure · inspect · route"| router
    router -->|"provider's native wire format"| llm
    router --> media
    router --> rt
    router --> tools
    router --> decision
```

## Annotations

- **Every edge to and from the router is a native format.** Clients never speak a
  router-specific protocol; providers are never asked to speak a client's format unless they
  already do.
- **The router is the only place formats meet.** Translation exists only here.
- **Coding agents are the first-class client** (Claude Code, Codex, Cursor, OpenCode, …), but
  any OpenAI- or Anthropic-shaped client is the same kind of actor.
- **Zero-setup clients (D15).** A client points at the router with any key its protocol
  requires (or a default) — no router-issued key to manage. The router owns the provider keys
  its modules declare and spends them on the client's behalf. An agent pointed here picks up
  **all** models and tools the router exposes.
- **One developer, one workstation.** atomic-router is a local daemon for a single operator
  on the machine where the agents run; no multi-tenant sharing (D10, Q1). The operator's door
  is a local admin HTTP API, not a CLI (D19).
- **Upstream surfaces** — semantics from aimlapi
  ([research](../docs/research/2026-12-21-aimlapi-surface-map.md)), D11–D12:
  - **Decision models** — System One-style models that answer typed questions with calibrated
    probabilities (`choice`, `confidence`, `probabilities`), served at `/v1/decisions`. A
    surface clients can call like any other model; the router never uses them to route (D17).
  - **Tools** — a catalog + run surface: a manifest (function-callable name, description,
    JSON-Schema `input_schema`, execution `sync|async`, pricing), exported as a
    function-calling definition per dialect and run sync or async. The router runs them
    (D21), and can resolve a model's tool calls itself: run the tool by name and feed the
    result back ([tool flows](./L3-flows/README.md)).
  - **Real-time models** — WebSocket sessions relayed in the provider's own protocol at
    SDK-derived paths; no unified realtime protocol in v1.
  - **Media models** — image generation/editing, video (submit → poll), audio, TTS/STT,
    embeddings, OCR: some synchronous, some async.
