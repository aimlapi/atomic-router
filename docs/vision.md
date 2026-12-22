# atomic-router — Vision

> The target picture. What this project is for, what it refuses to be, and what it looks like
> when it is done. Current state of every piece is tracked in [`spec/`](../spec/README.md);
> gaps are listed in [`spec/open-questions.md`](../spec/open-questions.md).

## 1. The one idea

**One local binary that every agent talks to, and that talks to everything an agent needs.**

A router at the boundary between agents and the model world. Any client speaks the API format
it already speaks. Any provider is a WebAssembly module that carries its own connector and
declares what it offers — models, tools, capabilities. Nothing about the router is tied to one
wire format, one provider, or one modality.

## 2. The problem

- **Agents speak incompatible formats.** OpenAI Chat Completions, OpenAI Responses, Anthropic
  Messages, realtime sockets, media endpoints. Every app and CLI picks one; every provider
  implements one or two. Crossing the formats by hand is where features and fidelity are lost.
- **Gateways are LLM-first and server-shaped.** LiteLLM (Python proxy), Bifrost, TensorZero,
  OrcaRouter-Lite and friends mediate chat completions. Providers are code inside the gateway —
  adding one means a PR to the gateway, a release, an upgrade. Tools, media, realtime and
  decision models are afterthoughts bolted onto a chat pipe.
- **Translation is lossy by default.** Existing routers normalize everything through one
  canonical shape and rebuild the request, dropping provider-specific fields. The original bytes
  rarely survive.
- **Local work lacks a local control point.** A developer running coding agents on one machine
  wants one endpoint holding their keys, budgets and request history, with prompts never leaving
  the machine — and wants to extend it without forking a Python monolith.

## 3. What atomic-router is

- **Rust, single binary, local.** Runs as one process on the machine where agents run.
- **Every API format, translated by Switchyard.** Request/response/stream translation rides on
  NVIDIA NeMo Switchyard (`switchyard-libsy` / `switchyard-protocol` /
  `switchyard-translation`), which normalizes OpenAI Chat Completions, OpenAI Responses,
  Anthropic Messages and Bedrock Converse.
- **Providers are WebAssembly components.** A provider module contains the entire connector —
  auth, request building, streaming, error mapping — and exports what it offers: models, tools,
  capabilities, prices. Dropping a `.wasm` into the providers directory adds a provider; no
  rebuild, no recompile.
- **Two faces: standardised APIs and an MCP server (D26, D27).** Where a spec exists, the
  router speaks it exactly: LLM chat (OpenAI Chat Completions, OpenAI Responses, Anthropic
  Messages), realtime (OpenAI Realtime first; Gemini Live, Grok Live), decision models
  (Typesafe Decisions API), TTS/STT (OpenAI audio spec). Everything else — media models,
  tools, the standardised models too — is exposed to agents as MCP tools, plus tools to
  administer the router itself with feature parity with the admin HTTP API.
- **Opaque where no spec exists (D26).** Media and tools are routed opaquely, unvalidated:
  one request in, one response out; the provider module encapsulates every multi-step
  exchange.
- **Infinite scalability (D27).** Thousands of tools can be connected at once; the MCP has
  tool search so an agent finds the right one.
- **A skill store (D41).** Agent Skills — the router's own and those bundled by providers —
  are served over MCP through the standard Skills extension, so knowledge is portable across
  agents instead of trapped inside one.
- **Everything an agent needs, through the same pipes.** LLM chat, tool traffic, media models,
  realtime sessions, decision models.
- **Zero-setup clients.** The provider module declares the keys it needs; the router owns the
  values and spends them for the client. An agent points at the router with any key its
  protocol demands and immediately sees every model and tool the router has accumulated.
- **One live database.** All settings — keys included — live in the local SQLite database and
  take effect when changed; config files, if any, only declare defaults (D24).
- **The spec is diagrams.** The design lives in layered Mermaid diagrams under `spec/`. A change
  starts by editing the diagram, not the code.

## 4. Target picture

```mermaid
flowchart LR
  subgraph actors[" "]
    agents["Coding agents<br/>Claude Code · Codex · Cursor"]
    apps["Apps & SDKs<br/>any OpenAI / Anthropic client"]
    human["Operator"]
  end
  router["atomic-router<br/>local · single binary"]
  subgraph upstream["upstream providers"]
    llm["LLM APIs"]
    media["Media models"]
    rt["Real-time models"]
    tools["Tool services"]
    decision["Decision models"]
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

The same picture, drawn as the system context layer: [`spec/L0-context.md`](../spec/L0-context.md).

### Illustrative journeys (target state)

- **An agent asks for a completion.** Claude Code sends an Anthropic Messages request to the
  router. The router decodes it with Switchyard, picks the target, asks the provider module for
  the completion in the normalized model, and encodes the stream back into Anthropic Messages.
- **Someone adds a provider.** They drop `acme.wasm` into the providers directory. It declares
  its models and tools; they appear in the catalog; clients can address them. No build of the
  router happened.
- **Two providers serve the same model name.** The router builds a fallback chain across
  them. If one provider misnames the model, the operator sets the right alias and it joins the
  chain (D18).
- **An agent calls a tool by name.** The router runs it and puts the result back into the tool
  call results (D21).
- **A coding agent hits its budget.** The router has per-request spend records the operator
  can read; whether budgets and caps exist too is open (Q41).
- **An image or a realtime session.** Same ingress, same provider modules, different API shape.
  (How far the router translates vs passes through each one: open.)

## 5. Pillars

1. **Single binary.** One artifact to install and run; no Python runtime, no docker-compose for
   the core. Extensions are wasm modules, not services.
2. **Providers are wasm — and only providers.** The connector is the module; no other plugin
   kind exists. Untrusted-by-default: a provider runs sandboxed in the router's Wasmtime host
   — default-deny capabilities, a per-request host allowlist, an epoch CPU budget, a memory
   limit — and gets only what it is granted (D23, D31). Installed from a GitHub release asset
   by id (D31).
3. **Format-agnostic by construction.** Switchyard is the translation core; the router never
   hand-rolls a wire format.
4. **Passthrough by default.** The router is a transparent pipe: it validates nothing beyond
   what routing needs, rewrites nothing, and returns whatever the provider answers — error or
   success. Translate only when crossing formats; anything a module exposes is reachable
   through the router API without the router learning its schema (D16).
5. **Everything an agent needs.** LLM, tools, media, realtime, decision models are first-class
   surfaces of one router, not plugins of a chat proxy.
6. **The spec is diagrams.** Layered, editable, diffable; the diagram is the contract. Prose
   explains a diagram, never replaces it.
7. **MCP-first.** The router is an MCP server with a handful of protocols implemented
   first-class; anything without a spec — and the router's own administration — is an MCP
   tool (D27).

## 6. Where it sits — and what it is not

- **Not a hosted gateway / SaaS.** Local-first: one developer, one machine, one process (D10). No tenancy, no shared-server mode.
- **Not an agent framework.** It routes and translates; it does not run agents.
- **Not an SDK.** Clients keep talking their native formats to a local endpoint.
- **Not a model provider.** It has no models of its own; it has providers.
- **Not a mount of LiteLLM.** No Python, no 100-file `provider_config`, no provider code in-tree.

## 7. Design principles

- **Draw it before you build it.** If a behaviour is not in a diagram, it is not designed.
- **Unknown ≠ undesigned.** Unknowns are drawn as `TBD`, numbered in the ledger, and asked —
  never silently guessed in code.
- **The boundary is the format.** Clients speak their native wire format; provider modules
  speak the normalized model. Only the router knows translation exists.
- **A transparent pipe.** The router routes; the provider decides. No validation, no rewriting,
  no schema the router has to learn (D16).
- **One owner per concern.** One module owns Switchyard types; one owns wasm; one owns bytes
  online. Boundaries do not leak.
- **Append, never rewrite.** Decisions (`docs/decisions.md`) and research (`docs/research/`) are
  append-only; changes supersede, they do not edit.
- **No dead abstraction.** A layer earns its place in the diagram or it is removed.

## 8. Open questions

The whole gap list lives in [`spec/open-questions.md`](../spec/open-questions.md). The first
order of business is to close them by interview, largest blast radius first.
