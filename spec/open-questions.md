# Open questions — the gap ledger

Every gap in the spec is a numbered question here. The `interview` skill closes them one per
turn: it picks the **least-specified, highest-blast-radius** open question, asks it, and writes
the answer straight into the owning diagram (plus an ADR when it is a decision).

**Ranking rule.** Least specified × largest blast radius. A question whose answer can move a
higher layer (L0–L2) comes before one that only moves L3 or L4. Within a layer, prefer the
question the most other questions depend on.

**Statuses.** `open` → `asked` (the question is with the person) → `answered` (the answer is
in the spec; row records where).

**Rules.** Never delete a row — mark it `answered` and say where the answer landed. When an
answer reveals new gaps, add new rows. If an entry is no longer real, mark it `answered` with
the reason.

| ID | Question | Why it matters | Status |
| --- | --- | --- | --- |
| Q1 | Who runs atomic-router — one developer's machine, a shared team gateway, or both? | Scope boundary: auth, tenancy, storage, UI, bind address (L0, L1, L2, Q14) | answered — A: local daemon, one developer, one machine (D10) |
| Q2 | What are "decision models" — what decisions does the router actually make with a model? | Routing policy layer, catalog, request flow (L0, L2, L3) | answered — a System One `/v1/decisions` surface; aimlapi also uses them as judges, atomic-router does not (D11, D17) |
| Q3 | What does "a provider exposes tools" mean — tool definitions merged into LLM requests, routed tool traffic, hosted MCP, all of it? | New surface + provider contract (L0, L2, L4) | answered — catalog + run surface; manifest (input_schema, sync\|async, pricing), definitions per dialect (D12; aimlapi Agent Tools) |
| Q4 | Provider module contract: what does a module export (WIT world), which wire formats can it speak, what does a call look like, how do streams cross the boundary? | `provider_host`, catalog, both flows, L4 shapes (L2, L3, L4) | answered — B: Switchyard-normalized boundary, no wire formats cross (D13) |
| Q5 | Control plane: config file only, CLI, local admin HTTP API, web UI — what exists? | `control`, config, operator UX (L1, L2) | answered — B without a CLI: the local admin HTTP API is the only control plane (D19) |
| Q6 | Secrets: a provider module declares which keys it needs (D15) and the values live in the database (D20) — how are they handed to the module? | provider_host, sandbox boundary (L2, L4) | answered — the module declares the values it needs; the operator sets them in the local SQLite database; all configuration is dynamic (hot-swap); config files only for defaults (D24) |
| Q7 | With the normalized boundary (D13), what is "passthrough": a codec-level identity round-trip when client format == provider format, a raw-bytes path for modules that speak a wire format natively, or dropped? | Request flow, fidelity promise (D4 amended, L3) | answered — the router validates nothing itself; it routes and returns the provider's answer, error or success (D16) |
| Q8 | How are models addressed and routed across providers — routes exposed, naming syntax (`provider/model`?), route table? | ingress, routing, catalog (L2, L3) | answered — B: bare model names; catalog maps name → providers; routing picks the provider (D14) |
| Q9 | What are "real-time models" concretely, and what does the router do with them (WebSocket proxy, format translation)? | New flow (L0, L3, L4) | answered — WebSocket relay in the provider-native protocol at SDK-derived paths, no unified protocol in v1 (D12; aimlapi ADR 0017–0019) |
| Q10 | What are "media models" concretely (image, audio, video) — sync endpoints or async jobs, polling, webhooks? | New flow (L0, L3, L4) | answered — image gen/edit, video submit → poll, audio, TTS/STT, embeddings, OCR; sync or async (D12; aimlapi endpoint map) |
| Q11 | What is the first vertical slice (MVP order)? | What gets built first, after the interview | open |
| Q12 | Observability: what is recorded per request, where does it live, what can the operator query? Budgets, rate limits? | `telemetry`, `store` (L2, L4) | answered — A: one record per request in SQLite (model, provider, wire format, status, latency, tokens, cost, error; no content), read via the admin API (D25) |
| Q13 | Config and state: formats, file locations, hot reload? | `config`, `store`, `control` (L1, L2, L4) | answered — B: one local database holds everything, written only through the admin API; no config file (D20) |
| Q14 | Client authentication: do clients use keys issued by the router, or pass provider keys through? What does the router bind to (loopback only)? | ingress, security (L1, L2) | answered — no client auth: any key (or a default) accepted; router owns provider keys declared by the modules; agents see ALL models and tools (D15) |
| Q15 | Naming and distribution: binary name, crate names, install path, platforms? | Packaging, repo identity | open |
| Q16 | What else is extensible besides providers — routing policies, translators, middleware? | Scope of the wasm host (L1, L2) | answered — A: only provider modules are wasm; routing, translation, telemetry are built-in (D23) |
| Q17 | Concurrency: provider instance pooling, long-lived streams, backpressure? | provider_host, L4 | open |
| Q18 | Is caching / dedup in scope? | telemetry, store (L2, L4) | open |
| Q19 | Failure semantics: retries, fallback targets, timeouts, upstream 429/5xx, module traps? | routing, both flows (L2, L3) | answered — A: fail over immediately on any error or timeout, no retries, one configurable default timeout; chain sorted by price by default (D22) |
| Q20 | Testing: provider conformance kit, golden-stream fixtures? | Verification loop | open |
| Q21 | Does the router modify requests beyond format translation (param mapping, system prompts, max_tokens normalization)? | Boundary of `translation` (L2, L3) | answered — no: the router validates and rewrites nothing beyond routing (D16) |
| Q22 | What does "atomic" in atomic-router commit to? | Identity, naming, pitch | open |
| Q23 | Do tool runs go through the router (catalog + run, sync/async, like aimlapi's tools service), or are tools only declared for function calling in model requests? | `tools` surface: flow, provider contract (L2, L3) — D15: agents pick up ALL exposed tools | answered — A: router runs tools (catalog + run, sync/async) and resolves tool calls in model requests (D21) |
| Q24 | Judged routing payload: adopt aimlapi's `router` request object verbatim (`decision_model`, `buckets[{name, when, models}]`, `default_bucket`, `min_confidence`, `force_bucket`, `ladder`), or a router-level policy config? | request schema, `routing` flow (L3, L4) | answered — moot: no judged routing (D17) |
| Q25 | The WIT world at the normalized boundary: the exact types (mirror of `LlmRequest`/`LlmResponseStream`, decisions, tool runs, media), how a stream crosses (WASI 0.3 streams of events), cancellation and deadlines. | `provider_host`, every flow, L4 (L2, L3, L4) | answered — B: `describe()` + one generic opaque `invoke(surface, model, payload)`; standardised surfaces adopt their spec exactly, everything else is opaque (D26); the MCP surface is D27 |
| Q26 | With bare names (D14): can a caller pin a provider instead of letting the fallback chain decide? (Matching is exact name; aliases fix drift — D18.) | routing (L2, L3) | open |
| Q27 | With bare names (D14), how does a client ask for judged routing — a reserved model name carrying the route table in the body, or an operator-configured policy? | routing addressing, request schema (L3, L4) | answered — no judged routing: decision models are just the decisions API surface (D17) |
| Q28 | If the router validates nothing (D16), what validates the router's own policy payload — buckets / route table — before spend (aimlapi refuses a malformed config before any judgement)? | routing, request schema (L3, L4) | answered — moot: no router-owned policy payload (D17) |
| Q29 | When several providers serve the same model name (D14), how does routing pick one — configured priority, price, health, round-robin? | routing, flow (L2, L3) | answered — providers list their models; the router builds a fallback chain across same-name models; operator aliases fix misnamed models (D18) |
| Q30 | What orders a same-name fallback chain — provider config order, catalog order, observed health/latency, or cheapest first? | routing, flow (L2, L3) | answered — sorted by price by default (prices from the provider module), possibly re-arranged when reliability drops (D22) |
| Q31 | The admin HTTP API: what are its endpoints/resources (providers, keys, aliases, catalog, records), request shapes, port, and does it need auth (loopback)? | `control`, L4 (L2, L4) | answered — A: REST resources over the state under a prefix, room for a web UI later (D34); listener/port open — Q55 |
| Q32 | Boot settings: if there is no config file (D20), how does the router learn its listen addresses, database path and anything else it needs to start — flags, env vars, defaults? | `config`, L4 (L1, L2) | answered — C: one small boot settings file, read once at start (D33) |
| Q33 | The database engine and schema: SQLite (which crate), redb, sled? One file where? What tables? | `store`, L4 (L1, L4) | answered — SQLite (the local sqlite instance) (D24); schema open — Q39 |
| Q34 | Router-side tool resolution: how does a request opt in, how does the loop work (run every tool call, feed results back, repeat until none), what are the limits, and which wire formats does it cover? | `tools` flow, request schema (L3, L4) | answered — A: always on, with priority client tools → router catalog → provider tools (D35) |
| Q35 | The "router as a CLI" idea for tools: should an agent be able to run a tool directly from the command line / as a simple command outside a model request? (person: undecided) | `tools` surface (L3) | open |
| Q36 | The tool API shape: routes for the catalog (list/search), `run`, runs (async handles, stop, feedback) — adopt aimlapi's `/v1/tools` set? | `tools` surface, ingress (L3, L4) | answered — the tool surface is the MCP server (D27): tools/list, tools/call, tool search — not aimlapi `/v1/tools` routes |
| Q37 | Reliability-aware re-ordering of the fallback chain (D22 "possibly"): what signal (error rate, latency), over what window, and in scope for v1? | routing (L2, L3) | open |
| Q38 | The default timeout: what value, global or per-provider/per-model, configured where? | routing, config (L4) | open |
| Q39 | The SQLite schema: which tables (providers, declared settings, aliases, records...), and where does the database file live? | `store`, L4 (L1, L4) | open |
| Q40 | A value a module declares: what shape (name, type, required, default), how is it validated and stored? | provider contract, `store` (L4) | open |
| Q41 | Budgets and rate limits: are they in scope (per key, per agent, global), or are request records (D25) all there is? | `telemetry`, `store` (L2, L4) | open |
| Q42 | The MCP surface: which MCP revision, transport (stdio, HTTP, SSE), how tools are named, how tool search works, and how the standardised models appear as MCP tools. | `mcp`, L4 (L2, L3, L4) | answered — search: a `search_tool(query)` MCP tool, hybrid full-text + semantic (Vamana, the improved HNSW) (D28); plugins install from git repos (D29); MCP detail still open — Q46–Q48 |
| Q43 | Opaque calls: the exact envelope of the single-in/single-out generic call — how the target (model, tool, kind) is addressed, input/output shape, errors. | `mcp`, provider contract (L3, L4) | answered — A: module-declared manifest (name, description, input_schema → MCP inputSchema); JSON in (URL/base64), module JSON/text out as MCP content (D30) |
| Q44 | MCP admin tools: which operations exactly, and how parity with the admin HTTP API is kept. | `mcp`, `control` (L2, L3) | answered — one annotated Rust function + macro generates both the REST route (`/api/v1/admin`) and the MCP tool: install provider, search tools, logs, fallback chains, model tables, settings (D37) |
| Q45 | Realtime protocol coverage: which families in v1 (OpenAI Realtime, Gemini Live, Grok Live) and how much of the realtime API surface is first-class. | realtime surface (L3, L4) | answered — aimlapi model: `openai-realtime` (the standard, xAI too), `openai-live` (GPT-Live), `gemini-live`; provider-native protocols at SDK-derived paths, no unified protocol (D38) |
| Q46 | Plugin install from git: what does a plugin repo contain (a prebuilt `.wasm` release, or source the router builds), pinned how (commit/tag), updates and rollback? | provider distribution (L4) | answered — B: a GitHub release asset by id `github:org/repo:release-tag:release-asset-name`; several plugins = several assets in one release; strong wasm isolation (D31) |
| Q47 | Semantic search embeddings: which model produces them (a local embedding model in the router, or a provider model), where is the index stored and how is it kept fresh? | `catalog`, search (L4) | answered — configurable: a lazily downloaded local model or a provider module's embedding model; embeddings + `/v1/models` are standardised API surfaces (D36); index details open — Q58 |
| Q48 | Search ranking: how full-text and semantic results merge — rank fusion, weights, rerank? | `catalog`, search (L4) | open |
| Q49 | MCP mechanics: which MCP revision and transport (HTTP on a local port? stdio?), how MCP tools are named (and how names avoid collisions across millions of plugins). | `mcp` (L2, L3, L4) | answered — A: Streamable HTTP (JSON-RPC 2.0) on the loopback, one endpoint, any key (D32); tool naming open — Q53 |
| Q50 | The opaque manifest beyond name/description/input_schema: `output_schema`, annotations, pricing, tags — and how the manifest maps to an MCP tool definition. | provider contract, `mcp` (L4) | open |
| Q51 | Plugin sources beyond GitHub (local path, another git host?) and update / rollback semantics — re-install a new tag, keep old instances? | provider distribution (L4) | open |
| Q52 | Wasm isolation details: budget numbers, memory limit, how a provider declares the outbound hosts it needs, and whether an asset is verified (hash/signature). | `provider_host` (L2, L4) | open |
| Q53 | MCP tool naming: how are tools named across millions of plugins so names never collide (e.g. `plugin_id__tool_name`, `asset/tool_name`)? | `mcp`, `catalog` (L2, L4) | open |
| Q54 | The boot settings file: format (TOML?), default path, how the binary is told where it is, and the exact set of settings it holds. | `config` (L1, L2, L4) | open |
| Q55 | Listeners and ports: does the admin API (and the MCP server) get its own listener/port next to the data plane, and what are the defaults (boot settings file — Q54)? | `config`, L1 (L1, L4) | open |
| Q56 | Tool-resolution loop limits: how many rounds, what happens when a tool errors mid-loop, and which wire formats the loop covers (chat only? messages, responses?). | `tools` flow (L3, L4) | open |
| Q57 | The local embedding model: which one (name, size, quantization), downloaded from where, and triggered when? | `catalog`, search (L4) | open |
| Q58 | The tool search index: where it lives (SQLite / sidecar file) and how it is built and kept fresh as plugins are installed and removed. | `catalog`, search (L4) | open |
| Q59 | The complete admin operation set: install/remove provider, search tools, logs, fallback chains, model tables, settings, aliases, records — what else, with what arguments and results? | `control`, `mcp` (L3, L4) | open |
| Q60 | How does a provider module serve a realtime session — its own WIT interface, or the opaque `invoke` with a bidirectional stream? | `provider_host`, realtime (L3, L4) | open |
