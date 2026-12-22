# atomic-router — Decisions

The ADR log. Append-only: an entry is never edited once written; a later entry supersedes it
and says so. One entry per decision, numbered `D1`, `D2`, … Statements of intent live here;
`spec/` is where the mechanism is drawn.

Format: **Decision** (what), **Why**, **Cost** (what it gives up), **Refs**.

---

## D1 — Rust, one binary, modular

*2026-12-21*

**Decision.** atomic-router is written in Rust and ships as a single binary with modular
internal crates. No runtime dependency beyond the binary itself; extensions are wasm modules,
not services.

**Why.** One artifact to install and run on the machine where agents run. In-process wasm
host, native async, and Switchyard itself is Rust. Module boundaries in a workspace keep the
ownership rules (one owner per concern) enforceable.

**Cost.** Rust build times and the wasm guest toolchain; we take on async-Rust complexity.

---

## D2 — Switchyard is the API-format library

*2026-12-21*

**Decision.** Use NVIDIA NeMo Switchyard as a library — `switchyard-libsy` (model pool, routing
algorithms), `switchyard-protocol` (normalized conversation/stream types), and
`switchyard-translation` (OpenAI Chat Completions, OpenAI Responses, Anthropic Messages,
Bedrock Converse) — pinned to an exact `0.5.x` version. Not `switchyard-server`. All Switchyard
types are confined to one adapter module.

**Why.** Stream translation across four wire formats is the hardest commodity part; Switchyard
already does it (research: [switchyard](./research/2026-12-21-switchyard.md)). Embedding the
crates keeps us a single binary and leaves listeners and policy to us.

**Cost.** 0.x with low download counts and a fast-moving API; upgrades may hurt. Pinning and
containing the types in one module is the mitigation.

---

## D3 — Providers are WebAssembly components

*2026-12-21*

**Decision.** Every provider is a WebAssembly component running in the router's in-process
Wasmtime host (component model, WASI 0.3 async), typed by a WIT world we define. The module
contains the entire connector and exports its models and tools.

**Why.** A new provider is a dropped-in `.wasm`, not a PR + release; providers are
sandboxed by default-deny capabilities; provider authors can use any language that targets
the component model. WASI 0.3's native async is what makes streaming across the boundary
practical (research: [wasm-provider-runtime](./research/2026-12-21-wasm-provider-runtime.md)).

**Cost.** Wasmtime version churn, `cargo-component` tooling lag, cold-start and backpressure
work; we own the WIT contract and its evolution.

---

## D4 — Passthrough first, translate on crossing

*2026-12-21*

**Decision.** When the client's wire format is the provider's wire format and nothing has to
change, request and response bytes go through untouched. Switchyard translation applies only
when crossing formats (or when a policy needs to modify the body).

**Why.** Fidelity: provider-specific fields survive. Latency: no parse-and-rebuild on the
common path. It is the brief's "passthrough requests to providers".

**Cost.** Two paths to test and observe; passthrough requests must still produce telemetry.

*Amended by D13:* the wasm boundary is normalized, so passthrough is no longer raw bytes by
construction. *Answered by D16:* passthrough is the router's posture — it validates nothing
beyond what routing needs and returns whatever the provider answers.

---

## D5 — Documentation layout

*2026-12-21*

**Decision.** Knowledge lives in four places, one purpose each:
[`docs/vision.md`](./vision.md) (target picture),
[`docs/research/`](./research/README.md) (dated, append-only research notes + index),
[`docs/decisions.md`](./decisions.md) (this append-only ADR log),
[`docs/architecture.md`](./architecture.md) (narrative design linking to `spec/`).
The diagram spec lives in [`spec/`](../spec/README.md).

**Why.** Each doc answers one question and is loaded on demand; nothing is inlined into the
always-loaded instructions (research: [agentic-repo-setup](./research/2026-12-21-agentic-repo-setup.md)).

**Cost.** More files to keep linked; the link map is the maintenance burden.

---

## D6 — AGENTS.md is the instruction file; CLAUDE.md imports it

*2026-12-21*

**Decision.** `AGENTS.md` is the only instruction file and holds rules only: non-negotiables,
where things live, change flow, skills, commands. No repository tour, no restating docs.
`CLAUDE.md` is a single `@AGENTS.md` import. Everything deeper is linked, not inlined.

**Why.** AGENTS.md is the cross-agent standard; Claude Code reads only `CLAUDE.md` when both
exist and follows the import when it is there. Context files raise cost >20% without
generally raising success, and repo overviews are the unhelpful part — instructions are the
part that works (research: [agentic-repo-setup](./research/2026-12-21-agentic-repo-setup.md)).

**Cost.** Agents must follow links to learn the system; a stale link hurts more than a
verbose file would.

---

## D7 — Skills are the unit of repeatable workflow

*2026-12-21*

**Decision.** Any workflow we want agents to run the same way lives as an Agent Skill:
canonical at `.agents/skills/<name>/SKILL.md` (read by Cursor/Codex/Copilot), with
`.claude/skills/<name>` symlinked to it so Claude Code loads the same file. First two:
`interview` and `change`.

**Why.** Progressive disclosure: only the name + description sit in every session; the body
loads on invocation (research: [agentic-repo-setup](./research/2026-12-21-agentic-repo-setup.md)).
One source file serves every agent.

**Cost.** Two paths (real dir + symlink) must stay in sync; skill descriptions consume context.

---

## D8 — The spec is layered diagrams; every change starts at a diagram

*2026-12-21*

**Decision.** The source of truth for the design is `spec/`: Mermaid diagrams in five layers —
L0 context, L1 containers, L2 components, L3 flows (one sequence per flow), L4 tech/data.
Any change begins by editing the diagram of the layer it touches; code follows the diagram.
`docs/architecture.md` is narrative that links to `spec/`; where they disagree, the diagram
is intent.

**Why.** Spec-driven development whose core is a diagram is reviewable at a glance where
markdown specs are walls of text (research: [spec-as-diagrams](./research/2026-12-21-spec-as-diagrams.md));
the C4 zoom levels give a change a natural home; a diagram is text, so it diffs and renders.

**Cost.** Discipline: every behaviour must be drawable; a diagram that lags the code is a bug.

*Superseded by D51:* diagrams are best-effort documentation, kept up to date — not a gate.

---

## D9 — Gap interview is a skill; gaps live in a ledger

*2026-12-21*

**Decision.** Undecided points are recorded in `spec/open-questions.md` (open / answered) and
closed by the `interview` skill: one question per turn, the least-specified and
highest-blast-radius gap first; every answer is written into the owning diagram immediately,
plus an ADR when it is a real decision.

**Why.** The spec is worth only what its unknowns are honest about; the interview pattern is
the recommended way to turn "not thought through" into a written spec (research:
[agentic-repo-setup](./research/2026-12-21-agentic-repo-setup.md)). One question at a time
keeps answers short and specific.

**Cost.** Interview turns are slow and serial; the ledger must be pruned as answers shift the
questions.

---

## D10 — Local daemon for one developer on one machine

*2026-12-21*

**Decision.** atomic-router runs as a local daemon for a single developer on the machine where
their agents run. No multi-tenancy, no shared-server mode, no team accounts. (Q1 = A.)

**Why.** The first-class client is a coding agent on a developer's workstation; the promise is
that prompts, keys and spend records never leave the machine. Existing local routers validate
the niche (research: [llm-router-prior-art](./research/2026-12-21-llm-router-prior-art.md)).

**Cost.** No team features by construction: a shared deployment would need its own design
(tenancy, auth, storage) rather than a config flag. Keep the door open by not baking
single-user assumptions into shapes, not by building for teams now.

---

## D11 — Decision models: System One judges, and a surface

*2026-12-21*

**Decision.** "Decision model" means what it means in aimlapi: a System One-style model that
answers typed questions with calibrated probabilities — `state` + `questions` (a `choice`
over options) in, `choice` + `confidence` (0–1) + `probabilities` out — served at
`/v1/decisions`. It is both a client-callable surface and the judge `routing` asks when a
policy names one: one choice question whose options are the policy's buckets (`name`,
`when`); the request runs on the first model of the chosen bucket that can take it; low
confidence or a failed judgement falls back to the default bucket (aimlapi's Dynamic Router
pattern, Q2 = C).

**Why.** It is the domain meaning already in production (research:
[aimlapi-surface-map](./research/2026-12-21-aimlapi-surface-map.md)). One primitive — a
choice among described options with a calibrated confidence — serves spam filters,
classification ladders and model tiering with no new machinery.

**Cost.** A judgement sits before every judged request: it needs a deadline, a breaker and a
measured confidence floor per decision model. A chat model is not a decision model.

*Amended by D17:* decision models are a surface only — the router never asks them to route.

---

## D12 — Surface semantics come from aimlapi

*2026-12-21*

**Decision.** The five surfaces keep aimlapi's shapes. **Tools** are a catalog + run surface:
a manifest (`id`, function-callable `name`, `description`, JSON-Schema `input_schema`,
`execution: sync|async`, `pricing`), definitions rendered per function-calling dialect, sync
runs or async runs with stop/feedback. **Media** are the image / video / audio / speech /
embedding / OCR endpoint families, sync or submit → retrieve. **Realtime** is WebSocket
sessions relayed in the provider's own protocol at SDK-derived paths (OpenAI Realtime,
GPT-Live, Gemini Live) — no unified protocol in v1.

**Why.** "Everything an agent needs" is aimlapi's list, and its shapes are proven in
production; clients reuse the same SDKs and mental model (research:
[aimlapi-surface-map](./research/2026-12-21-aimlapi-surface-map.md)).

**Cost.** We inherit aimlapi's quirks — per-protocol realtime relaying, many media endpoint
families — and must keep up as they change.

*Amended by D26/D27:* the surfaces keep these meanings, but the exposure changes —
standardised surfaces are first-class APIs; media and tools are opaque MCP tools (single in,
single out).

---

## D13 — The provider boundary is Switchyard-normalized, not wire bytes

*2026-12-21*

**Decision.** A provider module never sees a wire format. It receives Switchyard's normalized
model and returns a normalized stream — `LlmRequest` in, `LlmResponseStream` out, the
`RoutedLlmClient` shape — mirrored in the WIT world that types the component. The other
surfaces take their normalized equivalents in the same WIT world (decisions: `state` + typed
`questions`; tool run: manifest input; media: typed per family). Wire formats live only at the
router's edges: `translation` decodes the client's format into the normalized request and
encodes the normalized stream back. (Q4 = B.)

**Why.** One contract for every client format and every provider; a module knows no wire
format; Switchyard's codecs are used for everything the router touches; the normalized model
already carries tools, streaming events, usage and stop reasons.

**Cost.** Amends D4: passthrough is no longer raw bytes by construction — it is a codec-level
identity round-trip or a raw path yet to be defined (Q7). Provider authors target the WIT /
normalized types, not their provider's JSON.

*Amended by D26:* the WIT boundary is one generic opaque `invoke`; the normalized model stays
the payload for the standardised surfaces.

---

## D14 — Models are addressed by bare name; routing picks the provider

*2026-12-21*

**Decision.** A client names a model by a bare name — `claude-sonnet-5.5`, not
`anthropic/claude-sonnet-5.5` (Q8 = B). Provider modules declare model names; `catalog` maps
a name to every provider module that serves it; `routing` picks the provider among them
(policy and, when a bucket is judged, the decision model — D11).

**Why.** The caller wants a model, not a vendor; a local router is the one that knows which
provider can serve it, at what price and health. Unlike aimlapi, whose `<vendor>/<slug>` ids
are an account/billing concept, the router has no vendor to bill.

**Cost.** Needs a matching rule (what makes two providers' models the same model) and a way
for a caller to pin a provider — Q26. Name collisions become a routing concern.

---

## D15 — The router owns the provider keys; clients need no real key; everything is discoverable

*2026-12-21*

**Decision.** Provider modules declare the credentials they need; the router accumulates the
key values and uses them on the client's behalf (Q14). Clients bring no provider keys and
there is no router-issued key to manage: the loopback listener accepts any key the client's
protocol requires (or a default when the protocol sends none). An agent pointed at the router
picks up **all** models and tools the router has accumulated — the catalog is exposed whole.

**Why.** Zero setup: point the agent at the base URL with any token and everything the router
serves is there. The keys live in one place — the router — not in every agent's config.

**Cost.** No per-client access control or per-client budgets (a key is not an identity);
anything on the loopback can spend. The module's credential declaration is part of the
provider contract (Q25), and where the key values live is Q6.

---

## D16 — The router is transparent: no validation of its own

*2026-12-21*

**Decision.** The router does not validate request bodies. It reads only what routing needs
(the model name), routes the request to the provider module, and returns whatever the
provider answers — an error or a success. Anything a provider module exposes is reachable
through the router API without the router learning its schema. (Q7; closes Q21: the router
modifies nothing beyond format translation.)

**Why.** Anything can be exposed through the router very easily: a new surface or a
provider-specific parameter costs the router nothing. Errors stay the provider's own.

**Cost.** No early validation, no router-made friendly errors: a malformed request costs an
upstream call and returns the provider's error. The router's own policy payload (buckets,
route table) still needs some validation — Q28.

---

## D17 — Decision models are a surface, not a judge inside the router

*2026-12-21*

**Decision.** atomic-router never calls a decision model to route. A decision model is just
another model exposed through the decisions API (`/v1/decisions`): a client calls it when it
wants a judgement. `routing` does not ask one, there is no router-owned route table of
buckets, no `decision_model` field, and no judged-routing flow. (Q27; amends D11; closes Q24,
Q28 as moot.)

**Why.** The router routes and is transparent (D16); it holds no policy that spends on the
caller's behalf. A client that wants a judgement calls the decisions surface itself — the
aimlapi Dynamic Router pattern becomes a client-side loop, not router machinery.

**Cost.** No buckets, confidence floor or default-bucket fallback out of the box; a client
implements them. How `routing` picks among providers serving the same model stays plain and is
still open — Q29.

---

## D18 — Same-name models form a fallback chain; provider model tables; operator aliases

*2026-12-21*

**Decision.** Every provider module defines the table of models it serves. The router reads
those tables and, for each bare model name, dynamically builds a fallback chain across the
providers that serve it: the first answers, and on failure the next one in the chain does.
When a provider names a model incorrectly, the operator can pick the right alias for it
themselves, so the model joins the proper fallback chain. (Q29.)

**Why.** A name is the unit a client knows (D14); more than one provider serving it is a
chance for resilience, not a conflict. Aliases are the escape hatch for provider naming drift
without hard-coding a model identity table in the router.

**Cost.** The chain's order is not yet defined — Q30. Aliasing is operator work, and an
un-aliased misnamed model silently sits in a chain of its own. Fallback still needs its
failure semantics (Q19).

---

## D19 — The control plane is a local admin HTTP API, no CLI

*2026-12-21*

**Decision.** The operator drives atomic-router through a local admin HTTP API on the
control-plane listener. No CLI ships. Every operator action — providers, keys, aliases,
catalog, records — is an HTTP call. (Q5 = B, without the CLI.)

**Why.** One surface to document, script and call from anywhere — including agents. Nothing
extra to build or keep in sync.

**Cost.** A script has to curl it; no shell ergonomics out of the box. The API's shape,
port and auth are still open — Q31.

*Extended by D27:* the same operations are also MCP admin tools with feature parity.

---

## D20 — One local database is the state; the admin API is the only writer

*2026-12-21*

**Decision.** Everything the router keeps lives in one local database (Q13 = B): providers,
provider keys, aliases, records. It is written only through the admin API — there is no
hand-edited config file. Boot settings (listen addresses, database path) come from flags/env
(Q32); the database engine is still open (Q33).

**Why.** One store, one writer, one source of truth: the admin API acts on the running router,
so a change is live without file-watching or reload semantics. Nothing to hand-edit or get
wrong on disk.

**Cost.** Richer admin surface to build first; a bootstrapping path still needs flags/env.
The database engine and schema are our problem now (Q33).

*Amended by D24:* the database is SQLite, and settings are dynamic — the operator sets them in
the database and they hot-swap; config files only declare defaults. *Amended by D33:* boot
settings come from one small file read once at start.

---

## D21 — The router runs tools, and resolves tool calls itself

*2026-12-21*

**Decision.** Tools are a run surface, not just definitions (Q23 = A): the catalog is exposed,
the provider module implements each tool's `run`, and the router returns a sync result or an
async run handle. On top of that, the router can resolve tool calls itself: an agent's model
request carries tool names in its tool calls, the router runs them and puts the results back
into the tool-call results, looping until the answer has no more tool calls.

**Why.** The agent does not have to know where a tool lives — it calls a tool name, the
router resolves it from the catalog (D15: all tools are visible). The same provider module
that declares the tool implements it.

**Cost.** A router-side model→tool→model loop must be bounded, and its failure paths —
tool error, timeout, loop limit — are still open (Q19, Q34). How a request opts into
resolution is Q34; a CLI-style direct tool run is undecided (Q35); the tool API's routes are
Q36.

*Extended by D27:* tools reach agents as MCP tools (with search), not as aimlapi-style routes.

---

## D22 — Fail over immediately; the chain is sorted by price; prices come from provider modules

*2026-12-21*

**Decision.** On any upstream error or timeout the router moves to the next provider in the
fallback chain at once — no retries within a provider, one configurable default timeout
(Q19 = A). The fallback chain is **sorted by price by default**: price data is available from
the provider's module. The chain may be re-arranged when a provider's reliability drops
(Q30; "possibly" — the signal is Q37).

**Why.** Cheapest-first is the obvious default for a router that knows prices; failing over at
once keeps latency honest; no retry machinery to tune. Reliability re-ordering keeps a flaky
provider from always being tried first.

**Cost.** A single transient 429 fails over instead of retrying — a provider with a high
error rate silently costs more (the next-cheapest is used). The timeout value and the
reliability signal are still open (Q37, Q38).

---

## D23 — Only providers are wasm modules

*2026-12-21*

**Decision.** Provider modules are the only extension point (Q16 = A). Routing, translation
and telemetry are built-in code; the wasm host exists to add providers — models and tools.

**Why.** One extension kind to define, document and secure. The deep kernel is written once
in Rust; a wasm plugin system for policies or translators would be a second contract to keep.

**Cost.** A custom routing policy or translator means a change to the router. If that day
comes, it is a new decision, not a config flag.

---

## D24 — Settings are declared by the module, live in SQLite, and are dynamic (hot-swappable)

*2026-12-21*

**Decision.** A provider module declares the values it needs — API keys and every other
setting. The operator sets those variables in the local SQLite database. All configuring is
done through the database and is dynamic: changing a value takes effect without a restart
(hot-swap). This holds for everything, not only API keys. There are no config files for
configuration — config files may only declare defaults. (Q6; answers Q33: SQLite.)

**Why.** One place for state and settings; a change is live; nothing to reload and no file
to hand-edit.

**Cost.** The declared-value shape (name, type, required, default) and validation are still
open (Q40), as is the schema (Q39). Anyone who can write the database can change the config.

---

## D25 — One request record per request, in SQLite, read through the admin API

*2026-12-21*

**Decision.** Every request writes one record to the SQLite database (Q12 = A): model,
provider, wire format, status, latency, tokens, cost (computed from the provider module's
prices), error. No prompt or response content. The operator reads records through the admin
API. Structured logs are not the record.

**Why.** One place for state and history (D20); cost is a column, not a log grep. No content
kept by default — prompts stay the client's business.

**Cost.** No search inside prompts or responses; the table grows and needs pruning (retention
is open). Budgets and rate limits were not answered — Q41.

---

## D26 — One generic opaque invoke; standardised surfaces get first-class APIs, the rest is opaque

*2026-12-21*

**Decision.** A provider module exports `describe()` and one generic
`invoke(surface, model, payload)` whose payload is opaque (Q25 = B) — flexible enough for any
kind of thing to be connected without a new WIT interface per surface. On top of it the API
surface splits in two:

- **Standardised surfaces adopt their spec exactly**: LLM chat — OpenAI Chat Completions,
  OpenAI Responses, Anthropic Messages (Switchyard); realtime — OpenAI Realtime first, plus
  Gemini Live and Grok Live; decision models — the Typesafe Decisions API; TTS/STT — the
  OpenAI audio spec.
- **Everything without a spec is opaque**: media (video, images, sound) and tools. No spec is
  invented; routed transparently, unvalidated, single request in → single response out. The
  provider module encapsulates all multi-step communication (upload a reference, poll an id,
  then answer).

**Why.** Specs where they exist; no invented dialects where they don't. Single-in/single-out
keeps the router scalable — dedicated endpoints per tool would not scale.

**Cost.** Opaque calls get no translation and no validation (D16 already). The provider module
must do all the multi-step work. Discoverability needs a surface of its own — D27.

---

## D27 — The router is an MCP server: everything non-standard, the standardised models, and itself

*2026-12-21*

**Decision.** The router exposes an MCP server surface to agents. Through it:

- **MCP tools for everything non-standard** — media models, tools and the like — and for the
  standardised models too (a standardised model can be called as an MCP tool).
- **Tool search** in the MCP: the provider-module system allows thousands of tools at once,
  so an agent must be able to find the right one for the task.
- **Router-admin tools** — edit the router itself: configuration, fallback chains, everything
  — with feature parity with the admin HTTP API.

So the router is an MCP server with a handful of protocols implemented first-class via
standardised APIs. Text inference goes through those APIs; everything else goes through MCP
tools.

**Why.** "Infinite scalability": no fixed endpoint list — every provider module multiplies
what an agent can do; one surface for arbitrary things, one search to make them findable. And
an agent can administer the router the same way it uses it.

**Cost.** An MCP implementation to own; tool search quality is a product problem; two control
surfaces (admin HTTP API, MCP admin tools) must be kept at parity. MCP revision/transport and
tool naming are open — Q42; the admin operations — Q44.

---

## D28 — MCP tool search: one `search_tool`, hybrid full-text + semantic (Vamana)

*2026-12-21*

**Decision.** The MCP server exposes a `search_tool(query)` tool that combines **full-text
search** over tool definitions and related provider text (SQLite FTS5 / BM25) with **semantic
search** over the same data — using the improved form of the HNSW algorithm the Pinecone
article is about: **Vamana (DiskANN)** (NSG came between; Vamana beats both). The agent sends
something like `search_tool("screen recorder")` and gets the relevant tools. (Q42 = A,
smarter; research: [tool-search](./research/2026-12-21-tool-search.md).)

**Why.** "Infinite scalability" means billions of tools across millions of plugins — the
agent cannot read a list; a query in natural words has to be enough. Full-text catches exact
names, semantic catches intent.

**Cost.** An embedding path to pick (Q47 — which model, where the vectors come from), a
ranking merge to define (Q48), and an index to keep fresh as plugins come and go. Vamana is
memory-mappable, so a large index stays local.

---

## D29 — Plugins install from git repositories

*2026-12-21*

**Decision.** A provider module (plugin) can be installed into atomic-router straight from a
git repository. Anyone can publish one; installing all of them is a matter of installing
plugins — the router has to search across everything they expose (D28).

**Why.** The extension system's reach is the community's reach: no central registry is
required for a plugin to exist, and the router can point at any repo.

**Cost.** Trust and versioning: what a plugin repo must contain (a built `.wasm` release, or
source the router builds) is open — Q46. Installation, update and rollback semantics are
still to define.

---

## D30 — An opaque entry is its manifest; the MCP tool definition comes from the module

*2026-12-21*

**Decision.** Every opaque entry (a media model, a tool, a standardised model exposed as a
tool) ships a manifest from its provider module: `name`, `description`, JSON-Schema
`input_schema` (Q43 = A). That manifest becomes the MCP tool definition — its `inputSchema`
is the module's schema. Input is JSON (binary via URL or base64); output is the module's
JSON/text result surfaced as MCP content. The router validates nothing (D16).

**Why.** The module knows its own input best; the MCP tool list is generated straight from
what the modules declare, so a new plugin's tools appear with usable schemas and no router
code. Same manifest idea as aimlapi's Agent Tools (research:
[aimlapi-surface-map](./research/2026-12-21-aimlapi-surface-map.md)).

**Cost.** Manifest quality is the plugin author's job; a bad schema makes a tool unusable to
agents. The full field set beyond these three is open — Q50.

---

## D31 — Plugins are GitHub release assets by id; the wasm host isolates them hard

*2026-12-21*

**Decision.** A plugin is addressed by an id of the form
`github:<org>/<repo>:<release-tag>:<release-asset-name>`. The router fetches that release asset
for that exact release tag from that repo; the asset must be a compiled `.wasm` component
(Q46 = B). One repo can publish several plugins in the same release — one release asset each.
Installing or updating means naming a different tag. Because a plugin is third-party code,
the wasm host isolates it strongly: default-deny WASI (no ambient authority), outbound HTTP
only through a host capability gated by a per-provider host allowlist evaluated per request,
epoch-based preemption with a per-invocation CPU budget that aborts with a structured kind,
and a per-instance memory limit.

**Why.** No registry needed — GitHub releases are the distribution. Strong isolation makes a
random repo's plugin safe enough to run next to your keys (D15). Research:
[wasm-isolation](./research/2026-12-21-wasm-isolation.md).

**Cost.** GitHub is the only source in v1 (a local path or another host — Q51). Trust is the
capability boundary, not a signature — nothing verifies the asset's hash yet (Q52).

---

## D32 — The MCP server is Streamable HTTP on the loopback

*2026-12-21*

**Decision.** Agents reach the MCP server over **Streamable HTTP** (JSON-RPC 2.0) on the
router's loopback port — one endpoint, any key accepted (D15), like the rest of the router
(Q49 = A). No stdio bridge in v1.

**Why.** The router is a long-lived daemon (D10) on one machine; HTTP is one URL an agent can
be pointed at, like the standardised APIs. Streamable HTTP is the current MCP transport.

**Cost.** A client that only speaks stdio needs a shim (not ours to ship yet). Tool naming
across millions of plugins is unanswered — Q53.

---

## D33 — Boot settings come from one small file, read once at start

*2026-12-21*

**Decision.** Everything the router needs to start — listen addresses, database path, … —
comes from one small boot settings file, read once at start (Q32 = C). It is not
configuration: all configuration lives in the database and is dynamic (D24). The file's
format and location are still open — Q54.

**Why.** A daemon that binds ports and opens a database needs a few facts before a database
exists; a file is the quietest place for them. One read, no reload semantics.

**Cost.** A file the operator must find (its path is Q54); a wrong path fails boot.

---

## D34 — The admin API is REST resources under a prefix, with room for a web UI

*2026-12-21*

**Decision.** The admin HTTP API is REST resources over the state, under a path prefix
(`/<prefix>/plugins`, `/<prefix>/settings`, `/<prefix>/aliases`, `/<prefix>/models`,
`/<prefix>/tools`, `/<prefix>/records`): install a plugin by id, list/remove plugins, get and
run through settings, aliases, catalog, records. The prefix leaves room to serve a web UI
alongside it later (Q31 = A).

**Why.** One resource per thing the operator thinks about; a prefix means a future UI can live
on the same surface without a second server. Scriptable with curl, and the MCP admin tools
(D27) mirror the same resources.

**Cost.** A prefix name to pick; whether the admin API has its own listener and port is still
open — Q55.

---

## D35 — Tool resolution is always on, with a priority: client → router catalog → provider

*2026-12-21*

**Decision.** Router-side tool resolution is always on (Q34 = A), but names resolve through a
priority list: **the client's tools** (declared in the request) come first, then **ours** (the
router's `catalog`), then **the provider's own tools**. A tool call is run by the router only
when the name resolves to the catalog; a name the client declared is left to the client.

**Why.** Three pools of tools meet in one model response — the client's, the router's, the
provider's. The client's own definitions are the most specific thing in the request; the
router's catalog is next; the provider's built-ins last. No per-request opt-in to forget.

**Cost.** Name collisions now carry semantics; a model that "means" the provider's built-in
but names a catalog tool gets ours. The loop's limits are still open — Q56.

---

## D36 — Embeddings are configurable; embeddings and `/v1/models` are standardised API surfaces

*2026-12-21*

**Decision.** Embeddings for the semantic tool search (D28) are configurable (Q47): either a
small **local embedding model, downloaded lazily** — never packed into the binary — or a
**provider module's embedding model**. A provider module that serves embeddings exposes them a
standard way so there is a compatible API to call them. Embedding models are a
**standardised API surface** (OpenAI embeddings API), not only MCP. And every model name —
LLMs and embedding models — is exposed through an **OpenAI `/v1/models`-compatible listing**
(or the equivalent standard), so an agent pointed at the router fetches the model list
itself.

**Why.** An agent should discover what the router has without being told (D15). Embeddings
should be an ordinary model surface. A lazy local model means search works with no provider
configured; a provider's model means better quality when it exists.

**Cost.** A lazy download is a first-run network dependency to explain (Q57). The index's
place and rebuild policy are still open — Q58.

---

## D37 — Admin operations are Rust functions; one macro generates the REST route and the MCP tool

*2026-12-21*

**Decision.** Admin operations are written once as Rust functions annotated with a macro that
generates **both** the admin REST route (under `/api/v1/admin`) and the admin MCP tool. The
two surfaces are on par structurally — parity by construction (Q44). The operations include:
install / remove a provider, search tools, see the logs, edit the fallback chains and model
tables, settings, aliases, records — the router's whole administration.

**Why.** "Feature parity with the HTTP API" is only credible if it is not a checklist: one
annotation, two faces. The MCP surface is how an agent edits the router's settings.

**Cost.** The macro has to understand argument and result types well enough to emit both a
REST schema and an MCP input schema. The complete operation list is still open — Q59.

---

## D38 — Realtime is the OpenAI Realtime standard plus provider-native families, not a unified protocol

*2026-12-21*

**Decision.** Realtime follows aimlapi (Q45; research:
[realtime-in-aimlapi](./research/2026-12-21-realtime-in-aimlapi.md)): the standard is **OpenAI
Realtime** (`openai-realtime`, `GET /v1/realtime?model=` — xAI's voice models speak it too);
`openai-live` (GPT-Live, `GET /v1/live/sessions`) and `gemini-live` (the Gemini
`BidiGenerateContent` path) keep their own protocols at their SDK-derived paths. No unified
realtime protocol is invented in v1: each family is relayed in its own protocol, so a client
switches by changing only the base URL.

**Why.** Every family already has an SDK-derived path and a wire protocol; a common one
would be a fourth format to translate. OpenAI Realtime is the de-facto standard for the
others to look like.

**Cost.** Per-family policy and frame handling (aimlapi's per-family lock, limits, close
codes). How a provider module serves a session — Q60 — is still open.

*Reopened (Q61):* Switchyard has no realtime support, but the de-facto standard is OpenAI
Realtime (xAI and Inworld speak it; LiteLLM adapts Gemini Live into it — research:
[realtime-translation](./research/2026-12-21-realtime-translation.md)). *Superseded by D42:*
realtime unifies on OpenAI Realtime from day 0.

---

## D39 — MCP tool names are `<org>_<repo>__<asset>__<tool>`; one installed version per plugin

*2026-12-21*

**Decision.** An MCP tool (and the function-calling name derived from it) is named
`<org>_<repo>__<asset>__<tool>` — the plugin's GitHub coordinates, then the tool (Q53). A
plugin is usually a provider connector obeying our interface that exposes models, tools and
complex flows; its list may change often. It must be impossible to install two versions of
the same plugin — one installed version per plugin.

**Why.** Millions of plugins cannot collide if the name is the plugin id plus the tool; no
central registry hands out namespaces. One version at a time keeps the catalog, the fallback
chains and the tool names unambiguous.

**Cost.** Long names (function-calling limits still apply — lowercase, ≤ 64 chars). A second
version of a plugin is a replace, not a parallel install (rollback semantics — Q51).

---

## D40 — Local plugins: installed from a `.wasm` file on disk

*2026-12-21*

**Decision.** A plugin can also be a local `.wasm` file (Q53). Installing it means copying
its wasm module into a managed directory and leaving a record in the local database — and
maybe running an install method that initializes its local data and checks the connection
(that part is still open — Q63). The use case: the person asks an agent to build a plugin for
some missing functionality, the agent builds it and installs it from the local file.

**Why.** A plugin for my own need should not require a GitHub release first. The same
install path (copy + record) serves both sources.

**Cost.** Local files are not versioned by tag; updates are the operator's copy. Whether a
plugin gets a local data directory is Q63.

---

## D41 — The router is a skill store: Agent Skills over the MCP Skills extension

*2026-12-21*

**Decision.** The router serves **Agent Skills** (`SKILL.md` directories) through the
official **MCP Skills extension** (`io.modelcontextprotocol/skills`, SEP-2640, Final):
declare `resources` + the extension, implement `skills/list` and `skills/get`, serve files
through `resources/read` on `skill://…` URIs. It bundles its own skills and serves the skills
providers bundle — knowledge, not functionality, in the same format (research:
[skills-over-mcp](./research/2026-12-21-skills-over-mcp.md)).

**Why.** Has anyone encoded prompts/knowledge in MCP? Yes — this is the standard way: skills
stay outside the agent, portable across MCP clients, progressive-disclosure by design.

**Cost.** Host support for the extension is still landing in late 2026. Which skills the
router bundles, and how an agent is nudged to use them, is open — Q64.

---

## D42 — Realtime unifies on OpenAI Realtime from day 0

*2026-12-21*

**Decision.** The one client-facing realtime API is **OpenAI Realtime** (the WebSocket
`/v1/realtime` protocol) — from day 0 (Q61 = 2). Other families — Gemini Live, GPT-Live —
are adapted into the OpenAI Realtime surface behind the scenes (by the provider module and/or
the translator), exactly the "asymmetric adaptation" pattern LiteLLM uses for Gemini Live.
Supersedes D38's per-family native paths.

**Why.** OpenAI Realtime is the de-facto standard — xAI and Inworld speak it directly, and
every SDK already targets it. A client switches providers by changing the base URL; the
router owns the translation.

**Cost.** A translation adapter per non-OpenAI family (event names, turn lifecycle, VAD
knobs, 24 kHz ↔ 16 kHz audio, thinking config). How a provider module serves a session is
still open — Q60.

---

## D43 — The boot config lists the plugins installed by default

*2026-12-21*

**Decision.** The boot settings file (D33) defines a list of plugins installed by default.
They are the plugins the router brings up with on a fresh start.

**Why.** A fresh router should come up useful without the operator installing plugins one by
one through the admin API.

**Cost.** The boot path now touches the network (GitHub release assets, D31). What happens
when one cannot be fetched is open — Q65.

---

## D44 — Realtime sessions are module-side adaptation

*2026-12-21*

**Decision.** The provider module holds the realtime adaptation (Q60 = A). The router opens a
session and hands the module the OpenAI Realtime session request plus a stream of OpenAI
Realtime client events; the module speaks its provider's native realtime protocol (Gemini
Live, GPT-Live) inside and returns OpenAI Realtime events. The router stays format-agnostic.
Flow: `spec/L3-flows/realtime-session.md`.

**Why.** Same rule as everywhere else (D26): the module is the connector; the router knows no
provider wire format. No per-family adapter code in the router.

**Cost.** Every realtime module repeats the OpenAI Realtime adaptation; how it opens the
upstream WebSocket inside the sandbox is still open (Q52).

---

## D45 — Boot config: TOML at `~/.atomic-router/config.toml`, `--config` override, default state in the repo

*2026-12-21*

**Decision.** The boot settings file is **TOML** at `~/.atomic-router/config.toml`, overridable
with a single `--config <path>` argument (Q54 = B). The **default state of the config lives in
the router's repository**, so the default plugin list (D43) is visible to contributors like
any other file in the tree. It holds listen addresses, the database path and the default
plugins (D43).

**Why.** One predictable path, one flag to point elsewhere. Shipping the default state as a
repo file keeps the default plugin list reviewable instead of buried in code.

**Cost.** Two places to keep in step: the repo's default config and the settings the code
reads (Q66). Whether anything beyond listen addresses, database path and default plugins lives
in it is still open — Q66.

---

## D46 — Three listeners: data plane, MCP plane, admin API

*2026-12-21*

**Decision.** The router binds three separate listeners, each on its own port: the **data
plane** (the standardised APIs), the **MCP plane** (Streamable HTTP) and the **admin API**
(REST under `/api/v1/admin`) (Q55). Default port numbers are still open — Q67.

**Why.** Each face has its own traffic shape (streaming responses, long-lived MCP sessions,
operator calls) — separate listeners so one can never block another.

**Cost.** Three ports to configure and remember (the boot settings file holds them, D45).

---

## D47 — The router bundles its own skills; the MCP `instructions` field points agents at them

*2026-12-21*

**Decision.** The router ships a small set of its own `SKILL.md` skills (e.g. `atomic-router`,
`add-a-plugin`) and serves them alongside provider-bundled skills over the MCP Skills
extension (D41). The MCP server's **`instructions`** field tells every connecting agent that
these skills exist and to read them first (Q64 = B). Nothing is injected into model requests.

**Why.** Discovery alone leaves a dumb agent that never looks; the `instructions` field is the
MCP-native nudge — it rides the protocol, not the request (D16 stays intact).

**Cost.** An instructions blurb competes with everything else a client puts there. The
initial skill set is open — Q68.

---

## D48 — Plugins have an install hook and a private data directory

*2026-12-21*

**Decision.** Installing a plugin ends with a call to the module's **`install` hook** — once,
after the wasm is copied into the managed directory and recorded in the database (Q63 = C).
The hook initializes local data and checks the connection. Each plugin also gets a **private
data directory** under the router's managed directory.

**Why.** A connector that needs a token exchange, a cached index or a probe of the upstream
can set itself up once instead of on every call; its data stays its own.

**Cost.** A failing hook leaves an installed-but-broken plugin — the failure contract is
still open (Q69). The directory is another capability grant to define (Q52).

---

## D49 — Provider lists refresh on demand only

*2026-12-21*

**Decision.** A plugin's model/tool list is re-read on demand only (Q62 = B): when the plugin
is installed or reinstalled, when the admin calls a refresh, or lazily when a lookup misses.

**Why.** No timer burning CPU and network on every provider; the router only learns a list
when something needs it.

**Cost.** A provider that quietly adds a model stays invisible until a refresh or a miss.
The lazy path's exact mechanics are still open — Q70.

---

## D50 — The embedding model is configurable; the default is a small open model from Hugging Face, fetched at first need

*2026-12-21*

**Decision.** Which embedding model the semantic tool search uses is **configurable** in the
boot config — model and source (Q57 = C). The default choice is a **small open embedding
model, fetched from Hugging Face at first need** and cached in the managed directory — never
packed into the binary (D36).

**Why.** The operator can point at a better or self-hosted model; out of the box a small
default works with no provider configured, downloaded only when a search first needs it.

**Cost.** The first search in a fresh install waits for a download. The default model's name
and size are to be picked when the code lands.

---

## D51 — Diagrams are best-effort documentation, not a gate

*2026-12-21*

**Decision.** Drop the diagram-first requirement (supersedes D8). The `spec/` layers and their
Mermaid diagrams stay as documentation — best-effort, always kept up to date — but a change no
longer starts at, or waits for, a diagram. The ADRs, the research notes, the vision and the
architecture are the record.

**Why.** The diagram gate slowed changes without adding truth. Diagrams are a reading aid;
code, decisions and docs are the source.

**Cost.** Diagrams can lag if nobody updates them; "always kept up to date" is a norm, not a
gate.

---

## D52 — Any agent, any protocol, any model

*2026-12-21*

**Decision.** One of the router's goals: any agent can speak any protocol with any model —
Claude Code (Anthropic Messages) talking to DeepSeek through Switchyard, for example. The
client's wire format never limits which model or provider is reachable.

**Why.** The agent picks its protocol for convenience; the router is the one place where
formats meet (D2, D26).

**Cost.** Every supported client format has to translate to every provider's format —
Switchyard's codecs carry this.

---

## D53 — Prices are the plugin's: it creates its model table, writes defaults to the database, the user can edit them

*2026-12-21*

**Decision.** A provider plugin creates the table of the models it serves and defines the
correct pricing shape in it. Pricing is hard and provider-specific: LLMs charge for input,
output and cached tokens, but also for native tool calling and for different modalities;
media models charge by resolution, seconds, quality, references and much more. The plugin
exposes its price to the router (so usage is reported and cost calculated correctly) and to
the user. Its default prices are written to the router's database, and the **user can edit
them** — e.g. a personal discount from a provider. Prices live in the router.

**Why.** The plugin knows its own billing; the database copy lets the operator correct a
price locally without touching the plugin.

**Cost.** Every plugin carries a price model, and cost reporting must follow the shapes the
plugins declare.
