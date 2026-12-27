# atomic-router — Vision

> The target picture, first consolidated 2026-12-21 from decisions D1–D50 and updated
> 2026-12-27 to D1–D281. The record is [`architecture.md`](./architecture.md),
> [`decisions.md`](./decisions.md) (generated index; entries in [`decisions/`](./decisions/)) and the shapes in [`spec/`](../spec/README.md); the
> Mermaid diagrams are a best-effort reading aid kept up to date (D51); the gap ledger is
> closed (Q1–Q87; Q88–Q91 are open v0.5 follow-ups).

## 1. The one idea

**One local binary that every agent talks to, and that talks to everything an agent needs.**

atomic-router is an **MCP server with a small set of standardized APIs implemented first-class**. Where a
spec exists, the router speaks it exactly as a standardized API; everything else the world
offers is exposed to agents as **MCP tools**. Provider modules (plugins) are **WebAssembly components** —
installed from a GitHub release or a local file — that carry their whole connector and
declare what they expose: models, tools, skills, prices, the settings they need.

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

- **Rust, one binary, local, one developer (D1, D10, D46).** Three loopback listeners — data
  plane, MCP plane, admin API — one SQLite database, one Wasmtime host; binding off
  loopback is allowed and warned, with opt-in data-plane tokens/CORS, MCP token auth
  (`[mcp] require_token`, since a LAN MCP bind otherwise exposes all 39 admin tools), an
  MCP Host allowlist and live admin-token rotation for self-hosting (D135, D136, D211);
  the managed directory is private (0700 dirs, 0600 files, D199) with a documented backup
  set (D198). A busy port falls back to an OS-assigned port with the readiness line and
  `<managed_dir>/run.json` recording actual addresses, the installer sets up a per-config
  login service, and `atomic-router connect` / the admin UI Connect page hand a client
  the exact URLs and key rule (D180–D183, D190–D192, D196, D197).
- **Two faces to agents (D26, D27).** Standardized APIs adopted exactly — chat (OpenAI Chat
  Completions, OpenAI Responses, Anthropic Messages), realtime (OpenAI Realtime, adapted
  inside the module, D42/D44), decision models (Typesafe Decisions API with `model`, D92),
  audio TTS/STT, embeddings, images (OpenAI Images mapped onto a media entry, D143), and
  `/v1/models` — plus an MCP server (Streamable HTTP, 2026-07-28, D32/D75): opaque tools
  and media, `search_tool` (with prices, D143; name/tag-boosted, D242), admin tools, skills.
- **Opaque where there is no spec (D26, D30, D66).** Media and tools are single request
  in → single response out; the module owns the multi-step exchange; the manifest becomes
  the MCP tool definition under its composite name (D64).
- **Provider modules are wasm components (D3, D23, D31, D40, D147, D148).** Installed from
  a GitHub release asset (`github:org/repo:tag:asset`, a release URL or `file:/abs/path.wasm`),
  from a plugin registry (`registry:<id>`, D263) or a local `.wasm` file; one installed
  version per plugin; an install hook, a `sync()` that keeps the plugin's exposed resource
  list current (snapshot in its private `/data`; dynamic by default, D147), and a private
  data directory; strongly isolated in Wasmtime (default-deny WASI, host allowlist, CPU
  budget, memory limit). Plugins compose: a plugin declares dependencies and calls their
  entries/models through the host (`call-plugin`), so combo plugins sit above single
  providers (D148, D151). The aimlapi plugin ships in this repository and installs at boot
  from `[plugins] default`; the other seven plugins (openrouter, fal, monid, hirebase,
  atomic-mail-agentic, jev, jobs) live in the default registry repo
  `aimlapi/atomic-router-plugins` (D260–D262, D273) and install on demand through the
  registry, the Admin UI Discover tab or `[plugins] default`, plus a one-liner
  `install.sh` (D152).
- **A plugin ecosystem with a registry and auto-updates (D261, D265, D266).** A registry
  is a GitHub repo with a `registry.json` index (schema 1) and release assets; entries
  pin the asset's `sha256` and `size_bytes`, verified before install, and trust is the
  GitHub owner (no minisign on the index in v1, Q89). Community registries can be added
  with `admin_registries_*`; the default is `github:aimlapi/atomic-router-plugins`. The
  router checks the index (one ETag conditional GET) and offers newer compatible
  versions; updates are manual-apply, dependency-first and keep settings, operator prices
  and `/data` (D265, D266).
- **Host-managed OAuth (D270–D272).** A plugin can declare an `oauth` setting; the host —
  not the plugin — runs discovery (RFC 9728/8414), dynamic client registration, PKCE S256
  with `state`/`iss` checks, opens the browser, receives the loopback callback on the
  admin listener, refreshes single-flight with rotation and injects the access token into
  the plugin's settings snapshot (`get_setting("oauth")`). Tokens live in SQLite (0600)
  and are never shown. `atomic-mail-agentic` is the only Atomic Mail OAuth plugin
  (D273, D301).
- **Same-name models form a price-sorted fallback chain (D14, D18, D62).** Bare names; the
  catalog maps a (surface, name) to every plugin that serves it, cheapest `sort_price`
  first (plugin rate rules, operator-editable); fail over before the response starts;
  aliases rename rows into the target name so cross-provider rows join one chain
  immediately, and may shadow a real model name (D72, D187).
- **A transparent pipe (D16, D60, D88, D103, D129, D140).** No policy validation, no
  rewriting; the provider's answer — success or error — is what the client gets, in its
  wire format; unknown top-level fields survive in `extensions`; the request additions are
  merging catalog entries into a chat request's `tools` (D88; configurable via `[tools]
  merge = "matching"|"all"|"off"`, capped by `merge_max`, and measured per record in
  `prompt_breakdown`, D140, D147) and the configured system-prompt instruction (D129).
- **Cost is visible and bounded (D141).** `/v1/models?include=pricing,aliases` publishes
  effective prices and aliases; records filter/count by model, alias and plugin and export
  CSV (all matching rows, up to 10,000); `[limits] budget_usd` caps spend with 429
  `budget_exceeded` before upstream.
- **Zero-setup clients, one live store (D15, D20, D24).** The router owns the provider keys
  its modules declare; any client key is accepted; every model and tool is discoverable.
  State and settings live in one SQLite database (changing a value hot-swaps); a small TOML
  boot settings file (D33, D45) holds only what start needs.
- **The router edits itself (D27, D37, D63).** Each admin operation is one annotated Rust
  function generating both the REST route (`/api/v1/admin`, bearer token) and the MCP admin
  tool — parity by construction; 39 operations (the 20th, `admin_connect_info` / `GET /api/v1/admin/connect`, prints client connection details, D190; ops 21–24 are the update surface, 25 the usage analytics query, D247, D251; 26–29 plugin updates, 30–35 registries, 36–39 OAuth, D261, D266, D272; anonymous telemetry is design-only, D255). The router also keeps itself up to date from signed GitHub releases (D247) and can export its usage as a structured analytics query (D251). The same binary serves an embedded
  SolidJS + Tailwind admin UI on the admin listener (D131, D132) — every admin operation
  is a page, and static assets need no token.
- **Skills and pricing travel with plugins (D41, D47, D53, D62, D65, D153).** Agent Skills
  (`SKILL.md`) over the MCP Skills extension — the router's four user/authoring skills
  (≤ 64 KiB, bundled and offline; D212, D238) and plugin-bundled workflow skills — with `instructions`
  pointing at them; a plugin declares its prices as rate rules over usage measures and the
  router computes cost from them.
- **Scale to thousands of plugins (D267–D269).** Bounded in-memory LRU caches (wasm bytes,
  compiled components), single-flight off-thread compilation, a Wasmtime on-disk
  precompiled cache, lazy boot from persisted descriptor snapshots and due-time catalog
  sync keep boot under two seconds and memory bounded at N = 1000 local plugins — a
  3D-render-class media entry (`mesh_generate`, D278) rides the same media surface.
- **Any agent, any supported protocol, any model (D52).** Translation is the point: Claude
  Code on Anthropic Messages can talk to DeepSeek through Switchyard.
- **Docs live with the code (D51).** ADRs, a closed ledger, dated research, and layered
  diagrams that are a best-effort reading aid, always kept up to date.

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
- **An app generates an image.** It calls `POST /v1/images/generations` (OpenAI Images
  shape); the router resolves `model` to the catalog media entry (`aimlapi_image_generate_flux_schnell`
  on aimlapi, `fal_fal-ai_flux_schnell` on fal), invokes it on the media path, returns `{created, data: [{url}]}`, and keeps
  the output URL/metadata on the record (`media_output`) for the admin UI preview (D143).
- **An agent edits the router.** `admin_plugins_install`, `admin_settings_set`,
  `admin_aliases_set` … are MCP admin tools — the same 39 operations as `/api/v1/admin` (D37,
  D63).
- **An agent reads a skill.** The MCP `instructions` told it the router's own skills exist;
  it loads one with `skills/get` and `resources/read` (D41, D47).
- **A plugin is a whole workflow, not just a provider.** `provider-hirebase` bundles the
  `hirebase` skill with sixteen `hirebase_*` tools and the `provider-jobs` combo ships the
  `jobs` skill over it plus Atomic Mail and Jev — the universal toolbelt: the agent reads
  `skill://jobs/SKILL.md`, interviews the user into a profile, writes a truthful
  resume, sizes and searches Hirebase's live job index (lexical filters and neural
  matching), checks salary benchmarks and market insights, looks up companies, and
  assembles the application package for the user to submit (D130).

## 5. Pillars

1. **Single binary, local.** One artifact, one developer's machine (D1, D10).
2. **Plugins are wasm modules — the only extension kind.** Sandboxed by default (D3, D23,
   D31); dependencies let a plugin build on other plugins, so plugins span abstraction
   levels (D148).
3. **Two faces: standardized APIs and an MCP server.** Specs adopted exactly where they exist;
   MCP everywhere else (D26, D27).
4. **Opaque where no spec exists.** No invented dialects; single in, single out; the module
   encapsulates the rest (D26, D30).
5. **A transparent pipe.** The router routes; the provider decides (D16).
6. **Zero-setup, everything discoverable.** Router-owned keys; any client key; `/v1/models`;
   MCP `search_tool`; skills (D15, D36, D70, D41).
7. **Plugins from GitHub releases or a local file, strongly isolated.** (D29, D31, D40).
8. **Scale without a fixed endpoint list.** Plugins add tools and media without a fixed
   endpoint list; their catalogs sync from the provider (dynamic by default, D147) and
   expose the provider's full catalog — every model as a standardized `Model` row, every
   media model and tool as its own entry with its own schema and price (D290–D294);
   `search_tool` searches them (FTS5 in v1, D27, D28, D70).
9. **Docs live with the code.** ADRs, dated research, vision, architecture — with diagrams as
   a best-effort reading aid kept current (D51).

## 6. Where it sits — and what it is not

- **Not a hosted gateway / SaaS.** Local-first: one developer, one machine, one process (D10).
- **Not an agent framework.** It routes and translates; it does not run agents.
- **Not an SDK.** Clients keep talking their own wire to a local endpoint.
- **Not a model provider.** It serves models through provider modules; it runs no model of its
  own (D70: even the embedding model is a provider module's).
- **Not a LiteLLM wrapper or port.** No Python, no provider code in-tree; provider modules are wasm
  components (D1, D3).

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

Q88–Q91 are open v0.5 follow-ups in [`spec/open-questions.md`](../spec/open-questions.md);
the ledger closed on 2026-12-23 (Q1–Q80) and its 2026-12-24 design pass answered Q81–Q87. New gaps become new numbered rows there.
