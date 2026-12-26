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

---

## D54 — Canonical vocabulary and names

*2026-12-23*

**Decision.** One vocabulary everywhere; the glossary lives in
[`spec/glossary.md`](../spec/glossary.md). A **provider** is an upstream service; a **provider
module** is a **plugin** — the wasm component. The admin resources are **plugins, settings,
aliases, models, tools, records** ("providers", "keys" and "catalog" are not resource nouns:
keys are settings of kind `secret`; the catalog is the models and tools lists). The
client-facing realtime protocol is **OpenAI Realtime**; provider modules adapt **Gemini Live**
and **GPT-Live** ("Grok Live" in D26/D38 is the same family as GPT-Live — GPT-Live is the
name). **Request identity** means the request id, `requests.id` (UUIDv7, also the
`X-Request-Id` response header). Spelling in new prose: "standardized", "normalized".
**Surfaces**: chat, realtime, decision, audio (TTS, STT), embedding; **opaque entries**:
tool, media (image, video, music/audio, OCR) — TTS/STT are the standardized audio surface,
opaque media never includes speech.

**Why.** Names are the code's names; three resource lists, two realtime family names and two
spellings had drifted across the docs.

**Cost.** Earlier ADRs keep the old words (append-only); the glossary maps them.

---

## D55 — `store` is the only module that touches SQLite; three writers go through it

*2026-12-23*

**Decision.** `store` owns the single SQLite connection (WAL, foreign keys on, one writer
connection serialized behind a mutex; schema version in `PRAGMA user_version`,
`crates/store/migrations/NNNN_*.sql`). Every write goes through `store`'s typed methods.
The writers are: **`control`** (operator configuration — plugin records, settings, aliases,
price edits), **`telemetry`** (append-only `requests` + `request_attempts` rows, sent over a
bounded channel and written by a writer task; a full channel drops the record — a request is
never blocked), and **`catalog`** (derived rows — models, entries, skills, FTS rows — rebuilt
from descriptors). Boot-time default-plugin install calls `control`'s install operation.
Provider modules never touch SQLite: `control` writes a plugin's declared default prices
from its descriptor.

**Why.** Invariant 6 ("`control` is the only writer") was contradicted by telemetry, the
search index, price defaults and boot installs.

**Cost.** All schema knowledge lives in one crate; `catalog` and `telemetry` depend on
`store` APIs.

---

## D56 — Failover: `routing` returns the ordered chain, the caller drives attempts, commit point defined

*2026-12-23*

**Decision.** `routing.plan(model_name)` applies aliases (D72) and returns the ordered chain
of targets (`plugin_id`, declared model name, surface, `sort_price`, D62). The caller
(`ingress` for standardised surfaces) walks it: invoke `provider_host` for the first target;
**before the commit point** — the first response event written to the client — any upstream
error, timeout, wasm trap or missing setting discards the attempt and moves to the next
target; no retries within a provider. **After the commit point** there is no failover: a
mid-stream failure is encoded as the client wire format's error event and the stream closes
(D67). If the chain is exhausted before commit: the last attempt's provider error is
returned as-is, translated into the client's error envelope (D16); when the last failure was
a timeout or trap instead, the router returns `chain_exhausted` (502); when it was a missing
setting, `configuration_error` (400) (D67).
Every attempt gets one `request_attempts` row (D68). `routing` never sees attempt outcomes.

**Why.** "`routing` walks the chain" contradicted "`routing` returns a target", and no flow
had a failure edge.

**Cost.** `ingress` carries the attempt loop; routing stays pure policy and learns no health
signal in v1 (D78).

---

## D57 — Provider contract: WIT world `atomic-router:provider@0.1.0`

*2026-12-23*

**Decision.** The boundary is the WIT world in
[`spec/provider-contract.md`](../spec/provider-contract.md), implemented as
`wit/provider.wit` (package `atomic-router:provider@0.1.0`). A module exports `describe()`,
`install()` and `invoke(call)` and imports the host interface (`get-setting`, `http-request`,
`ws-connect`, `log`, `now-ms`). `invoke` takes `{surface, model?, entry?, payload:
list<u8>}` where the payload is a UTF-8 JSON envelope with a `schema` string (shapes per
surface in the contract) and returns `complete(bytes)`, `stream<list<u8>>` or a
`session-handle` (inbound/outbound streams), or `provider-error {status, code, message}`.
`describe()` returns the descriptor: models (`declared_name`, surface, capabilities, price),
entries (kind `tool` | `media`; manifest: `name`, `description`, `input_schema`,
`output_schema?`, `tags`, `price`), skills, settings (`name`, `kind`, `required`,
`default?`, `description?`), and `hosts` (outbound host allowlist). `install()` runs once
after the module is copied and recorded. Contract versioning: the host accepts `0.1.x`; a
module built against another version is recorded `incompatible` and skipped until replaced.

**Why.** The boundary was names without types: no surface domain, no payload encoding, no
stream or error form, no `install` in the export list.

**Cost.** The WIT world is our compatibility surface within 0.1.x; a breaking change bumps
the package version and requires reinstall.

---

## D58 — Realtime crosses the wasm boundary as OpenAI Realtime event JSON (exception to invariant 4)

*2026-12-23*

**Decision.** For `surface = realtime` the payload is OpenAI Realtime JSON chosen by the
client: `invoke` receives `{"schema":"atomic-router.realtime.session/v1","model":"<declared>","session":<json>?}`
and returns a `session-handle` whose inbound and outbound streams carry **OpenAI Realtime
JSON events verbatim** (one JSON object per stream item). The module adapts its provider's
native protocol (Gemini Live, GPT-Live) inside and emits OpenAI Realtime events (D44). This
is the one deliberate exception to "no wire format crosses the wasm boundary"; invariant 4
is restated accordingly.

**Why.** D44 already handed the module OpenAI Realtime events; pretending no wire format
crosses was a contradiction.

**Cost.** Realtime modules must know the OpenAI Realtime event schema; the host relays
events without interpreting them.

---

## D59 — Deadlines, cancellation, CPU/memory budgets and concurrency limits

*2026-12-23*

**Decision.** Timeouts are boot settings `[timeouts]` (ms unless suffixed `_s`), with
defaults: `first_event_ms = 30000` (per provider attempt, invoke start → first response
event; before commit, exceeding fails the attempt and failover may proceed; for
non-streaming standardized calls it bounds the whole attempt); `idle_ms = 60000` (max gap
between response events after commit → in-protocol stream error); `total_ms = 600000`
(whole logical client request, all rounds and attempts); per-surface invocation deadlines
`tool_run_ms = 60000`, `media_ms = 300000`, `decision_ms = 30000`, `audio_ms = 300000`,
`embedding_ms = 30000`; realtime `realtime_idle_s = 300`, `realtime_max_s = 3600`.
**Cancellation**: client disconnect, or failover abandoning an attempt, cancels the
invocation in `provider_host` (drops the guest future, resets/recycles the instance, drops
the module's upstream request). A realtime session ends on client close, peer close, idle
or max duration; the host drops the session handle (the module closes its upstream socket)
and closes the WebSocket. **Budgets**: per invocation `cpu_budget_ms = 5000` on Wasmtime
epochs (structured abort `cpu_budget`) and `memory_mib = 256` per instance; a realtime
session gets a fresh CPU budget per event dispatch on one instance. **Limits**:
`max_instances = 64` (pooled pre-instantiated instances, one per active invocation; extra
calls wait), `max_realtime_sessions = 16`, `body_limit_bytes = 10485760` (413 beyond),
`max_plugin_bytes = 67108864`; `tool_rounds` (D61), `telemetry_queue` (D68),
`refresh_min_interval_ms` (D77). **Concurrency**: invocations borrow an instance from the
pool and return it reset; `store` serializes writes; `catalog` is served from an immutable
snapshot swapped on change; telemetry is asynchronous.

**Why.** One scalar timeout applied to every surface had no value, no locus and no cancel
path; media jobs and realtime sessions span different timescales.

**Cost.** More boot knobs; modules must tolerate cancellation mid-stream.

---

## D60 — Transparency: parse only what routing and translation need; `extensions` preserve unknown fields

*2026-12-23*

**Decision.** "The router is transparent" (D16) means no policy validation and no
rewriting: it returns the provider's success or error, translated into the client's wire
format. It does parse what it must: the JSON envelope to read `model` (required string;
bad JSON or no model → 400 `invalid_request`), the fields the surface's codec decodes, and —
for chat — tool calls when tool resolution runs (D61). Unknown top-level client fields are
captured in the normalized request's `extensions` object and re-emitted verbatim when
encoding back to the **same** wire format; **crossing formats** emits only the normalized
fields. A JSON body that cannot be decoded into the surface's normalized request is 400
`invalid_request`. Nothing else is validated — field types and ranges, unknown tool names
and provider-specific parameters are the provider's business.

**Why.** "Rewrites nothing" could not coexist with a typed decode/re-encode without a
preservation rule.

**Cost.** Same-format round trips keep unknown fields; cross-format ones keep only the
normalized model.

---

## D61 — Tool resolution: always on for chat; `ingress` owns the loop; 5 rounds; errors become tool results

*2026-12-23*

**Decision.** Applies to the three chat wire formats; not to realtime or the other
standardized surfaces. On a chat response round the router collects the round's tool calls.
If **every** tool call in the round resolves to the router catalog (by registered MCP name,
D64) and none is shadowed by a client-declared tool of the same name (D35), the router runs
each in order through `provider_host` (`surface = tool`, `entry = mcp name`, payload
`{"arguments": <parsed arguments>}`), appends the results to the normalized conversation as
`tool` messages, and starts the next model round in the same client stream. The tool-call
events of a resolved round are **not** forwarded. If any tool call is left for the client
(client-declared, unknown, no provider), the router forwards the whole round's tool calls
and ends the loop. At most `tool_rounds = 5` tool-resolution rounds per request; after the
fifth, further tool calls are forwarded. A failed or timed-out tool run is not retried: its
result is fed back with `is_error = true` and text `{"error":{"code","message"}}`. Text and
reasoning deltas are forwarded live; the commit point is the first event written to the
client (D56) — if nothing has been written yet, a later round may still fail over. Streaming
and non-streaming requests behave the same; the client sees one response in its wire
format, the final round's finish reason and content, and usage summed over rounds. Every
model round and tool run is a `request_attempts` row on the same request (D68);
`tool_rounds` counts the rounds that ran tools.

**Why.** "Always on" had no owner, no loop shape, no limits and contradicted transparency.

**Cost.** Tool results must be expressible in the normalized conversation for all three
formats; streaming clients never see intermediate tool-call events.

---

## D62 — Pricing: rate rules over usage measures, computed by `telemetry`; `sort_price` sorts chains

*2026-12-23*

**Decision.** A price (D53) is a JSON descriptor, not plugin DDL:
`{"currency":"USD","rules":[{"measure":string,"rate":number,"per":number}]}`. Cost of an
invocation = Σ over the usage measures the normalized `usage` block reports
(`input_tokens`, `output_tokens`, `cached_input_tokens`, plus `measures: {name: number}`)
of `quantity × rate / per`; a measure with no rule costs 0. `telemetry` computes cost from
the stored price row, never the module. Default prices come from `describe()`; `control`
writes them into `models.price` / `entries.price` with `price_source = 'plugin'`. An
operator edit sets `price` and `price_source = 'operator'`; on describe/refresh only
`plugin_price` and `price_source = 'plugin'` rows are overwritten — operator edits persist
until a reset (`models_reset_price` / `tools_reset_price`) restores `plugin_price`. Chain
sort scalar: `sort_price` = Σ canonical usage of the surface × rates / per, with canonical
usage: chat `{input_tokens: 1000, output_tokens: 1000}`, embedding `{input_tokens: 1000}`,
decision `{requests: 1}`, audio-tts / audio-stt / realtime `{seconds: 60}`, media/tool entry
`{calls: 1}`. A price with no matching rule has `sort_price = ∞` and sorts last; ties break
by `plugin_id`, then declared name. Amends D53: no plugin-authored tables; the router owns
the schema.

**Why.** "Creates its model table" gave two sources of truth, no cost owner and no
comparable scalar for "sorted by price".

**Cost.** Plugins express prices as named measures + rates; exotic pricing is encoded by
whichever measures the plugin reports.

---

## D63 — Admin operations: 19 operations, canonical resources, REST and MCP from one function

*2026-12-23*

**Decision.** Canonical resources: plugins, settings, aliases, models, tools, records. The
complete operation set — REST under `/api/v1/admin`, one MCP admin tool each (shapes in
[`spec/data-shapes.md`](../spec/data-shapes.md)):

| resource | operations (MCP tool names; REST paths in data-shapes) |
| --- | --- |
| plugins | `admin_plugins_list`, `admin_plugins_get`, `admin_plugins_install`, `admin_plugins_remove`, `admin_plugins_refresh` |
| settings | `admin_settings_list`, `admin_settings_set` |
| aliases | `admin_aliases_list`, `admin_aliases_set`, `admin_aliases_remove` |
| models | `admin_models_list`, `admin_models_set_price`, `admin_models_reset_price` |
| tools | `admin_tools_list`, `admin_tools_search`, `admin_tools_set_price`, `admin_tools_reset_price` |
| records | `admin_records_list`, `admin_records_get` |

Both faces stay: scripts and people curl REST; agents use the MCP admin tools (D37). The
`#[admin_op]` macro in `crates/control-macros` generates the axum route and the MCP tool
registration (name, description, input schema from the argument struct with `schemars`,
result as MCP text JSON) from one annotated async function.

**Why.** Three resource lists disagreed and the operation set was open (Q59).

**Cost.** The macro constrains argument types (serde + schemars); secret values are masked
unless `reveal=true` (D69).

---

## D64 — MCP tool names: one composite rule, local plugins, 64-char normalization, router-owned names

*2026-12-23*

**Decision.** A plugin's tool and media entries are named: GitHub plugin
(`github:<org>/<repo>:<tag>:<asset>`) → `<org>_<repo>__<asset>__<tool>`; local plugin
(`local:<stem>`) → `local_<stem>__<tool>`, where `<tool>` is the manifest's `name` (the
plugin-local name, also the `entry` value in `invoke`). Normalization: lowercase every
character, replace anything outside `[a-z0-9_-]` with `_`; if the result exceeds 64 chars
(the function-calling limit), the name becomes `raw[..55] + "_" + sha256_hex(raw)[..8]`
(64 chars). The normalized name is the registered MCP tool name, the function-calling name
and a unique key; a collision fails the install (`conflict`). Router-owned MCP tools contain
no `__`: `search_tool` and `admin_<resource>_<verb>` (19 names, D63), so they never collide
with plugin tools.

**Why.** `<org>_<repo>__<asset>__<tool>` had no story for local plugins and ignored the
64-char limit.

**Cost.** Long or unusual coordinates are truncated and hashed (still readable for sane
names).

---

## D65 — Provider-bundled skills travel in the descriptor; the router bundles two skills

*2026-12-23*

**Decision.** A descriptor carries `skills: [{name, description, files: [{path, contents:
bytes}]}]`. Limits: ≤ 16 skills per plugin, ≤ 32 files and ≤ 128 KiB per skill; `path` is
relative, no `..`, and the skill must include `SKILL.md` with `name` and `description` in
its frontmatter. `catalog` stores them; the MCP server serves them under
`skill://<owner>/<skill>/<path>` where `<owner>` is the plugin slug (router skills use
`router`). A violation fails the install (`invalid_skill`). The router bundles two skills:
**`atomic-router`** (endpoints, models, `search_tool`, admin tools, when to read the second)
and **`add-a-plugin`** (how to build and install a provider module), stored at
`skills/atomic-router/SKILL.md` and `skills/add-a-plugin/SKILL.md` and embedded in the
binary.

**Why.** §5.2 enumerated what a module declares and omitted skills, though provider-bundled
skills were served; the initial bundled set was open (Q68).

**Cost.** Skills are inlined in the descriptor (size-capped); no new host capability.

---

## D66 — Opaque calls: sync single-in → single-out in v1; manifest fields; no async run handle

*2026-12-23*

**Decision.** In v1 an opaque entry call is one `invoke` returning one `complete` result
within the surface deadline (`media_ms` / `tool_run_ms`); the module encapsulates every
multi-step exchange (uploads, polling). D21's "sync result or async run handle" is deferred:
no run handle, no stop or feedback in v1. Envelope: request payload
`{"schema":"atomic-router.opaque.request/v1","arguments":<the MCP tools/call arguments object>}`;
result `{"schema":"atomic-router.opaque.response/v1","content":[{...text|image|resource...}],"is_error":bool,"usage":{"measures":{name:number}}?}`
(content blocks exactly the MCP `CallToolResult` content types). The router passes `content`
and `is_error` into the MCP result unchanged. Manifest fields: `name`, `description`,
`input_schema` (JSON Schema object), `output_schema` (optional), `tags` (list of strings
for search), `price` (D62). Media entries and tool entries share the manifest.

**Why.** "Single request in → single response out" contradicted the async run handle, and
the call envelope was undefined.

**Cost.** Long jobs block one invocation instance for up to `media_ms`; async handles come
later.

---

## D67 — One router error model and one envelope per listener

*2026-12-23*

**Decision.** `RouterError {kind, status, code, message, details?}` with kinds and HTTP
statuses: `invalid_request` 400 (bad body, missing/invalid model, bad arguments),
`payload_too_large` 413, `unsupported_media_type` 415, `unauthorized` 401 (admin token),
`unknown_model` 404, `not_found` 404, `method_not_allowed` 405, `configuration_error` 400
(`missing_setting` with details), `conflict` 409, `chain_exhausted` 502, `timeout` 504,
`wasm_trap` 502, `provider_error` (the provider's status; D16), `internal` 500, `cancelled`
499 (recorded only). Envelopes:

- **OpenAI** (Chat, Responses, Embeddings, Audio): `{"error":{"message":…,"type":code,"param":null,"code":code}}`.
- **Anthropic Messages**: `{"type":"error","error":{"type":…,"message":…}}`, type mapped from
  status (400 `invalid_request_error`, 401 `authentication_error`, 403 `permission_error`,
  404 `not_found_error`, 429 `rate_limit_error`, 5xx/other `api_error`).
- **Decisions**: `{"error":{"code":code,"message":message}}`.
- **MCP**: protocol errors as JSON-RPC errors (`-32602` unknown tool / bad params, `-32603`
  internal); a tool execution failure is `CallToolResult{isError:true,content:[{type:"text",text:"{\"error\":{\"code\",\"message\"}}"}]}`.
- **Admin REST**: `{"error":{"code":code,"message":message,"details":…?}}`.
- **Mid-stream, after commit** (D56): OpenAI Chat SSE `data: {"error":{…}}\n\n` then close;
  OpenAI Responses `event: error\ndata: {"type":"error","code","message","param":null}\n\n`;
  Anthropic `event: error\ndata: {"type":"error","error":{"type":"api_error","message"}}\n\n`;
  Realtime server event `{"type":"error","error":{"type":"server_error","code","message"}}`
  then WebSocket close 1011.

Provider errors cross the wasm boundary as `provider-error{status, code, message}` and the
listener maps them to the envelope above; D16's "as it is" means the provider's message is
not rewritten, not that a foreign envelope is returned.

**Why.** Router-originated errors (unknown model, exhausted chain, trap, timeout) had no
envelope; D16 covered only provider answers.

**Cost.** `translation` owns one error mapping table per wire format.

---

## D68 — Request records: one `requests` row per client request, one `request_attempts` row per attempt

*2026-12-23*

**Decision.** Boundary: a `requests` row is written for every client operation that reaches
a provider or runs a catalog tool — standardized API calls (chat, decision, audio,
embedding; one row per realtime WebSocket session) and MCP `tools/call` on a catalog entry.
`tools/list`, `search_tool`, skills and admin operations are not recorded. Columns (DDL in
`spec/data-shapes.md`): `id` UUIDv7 (also `X-Request-Id`), `started_at`/`finished_at` unix
ms, `kind`, `wire_format`, `model` (as requested), `status` ok|error|cancelled,
`http_status`, `latency_ms`, `tokens_in`/`tokens_out`/`cached_tokens_in`, `cost_usd`,
`error_code`, `error_message` (≤ 512 chars, no content), `attempts`, `tool_rounds`.
`request_attempts`: `id`, `request_id`, `attempt_index`, `kind` model|tool, `plugin_id`,
`provider_model`, `entry`, `status`, `http_status`, `latency_ms`, tokens, `cost_usd`,
`usage` JSON, `error_code`, `error_message`, `started_at`. Failover attempts, tool-resolution
model rounds and tool runs are all attempt rows on the same request. Retention:
`[telemetry] retention_days = 30` (0 = keep forever); pruning deletes older rows at boot and
every 24 h (attempts cascade). No prompt or response content is ever stored.

**Why.** "One record per request" had no identity, timestamp, cardinality or retention.

**Cost.** Two tables; the 30-day default loses long-term history unless raised.

---

## D69 — Threat model and security posture: admin bearer token, redaction, unsigned-but-hashed plugins

*2026-12-23*

**Decision.** Trust boundary: loopback on a single-developer machine. All three listeners
bind `127.0.0.1`. The data plane and the MCP plane accept any key or none (D15); the admin
API requires `Authorization: Bearer <token>`, where the token is 32 random bytes
(lowercase hex) in `<managed_dir>/admin.token`, mode 0600, generated at first boot (401
`unauthorized` otherwise). No CORS headers; JSON bodies on POST/PUT (multipart for STT) —
which blocks casual cross-origin browser calls. Threat model in `spec/security.md`:
malicious website / DNS rebinding → loopback bind, no CORS, admin token, JSON content-type;
malicious plugin → default-deny WASI, one preopen `/data`, exact-host HTTP allowlist from
`hosts`, CPU and memory budgets, settings scoped to the calling plugin; trust anchor is the
pinned release tag, the wasm sha256 is recorded at install and shown by `admin_plugins_get`,
**no signature in v1**; other local processes → may spend on data/MCP (accepted, D15), may
not read settings without the 0600 token file. Secret settings are masked in
`admin_settings_list` (`"••••"`) unless `reveal=true`; keys never appear in records, errors
or logs. Request identity is the request id (`X-Request-Id`, D54).

**Why.** No threat model existed, admin auth was absent from the ledger, and "authenticate"
in a flow contradicted any-key.

**Cost.** One token file to manage; data and MCP stay any-key by design.

---

## D70 — Tool search in v1 is SQLite FTS5 only; semantic search, embedding index and local embedding model deferred

*2026-12-23*

**Decision.** `search_tool(query, limit?)` ranks opaque entries (tools + media) by SQLite
FTS5 `bm25()` over `entries_fts(name, description, tags, schema_text)`; ties break by
`mcp_name`. No embeddings, no vector index, no local embedding model in v1: the semantic
half of D28 and D50 (the Hugging Face embedding model and its boot-config key) are deferred.
The `/v1/embeddings` standardized surface stays, served by provider modules that declare an
`embedding` model. The index is a virtual table in the same SQLite database, updated in the
same transaction as catalog changes and fully rebuilt at boot when its row count differs
from `entries`. Supersedes the semantic half of D28 and D50.

**Why.** Vamana plus an embedding runtime and a download were gold-plating for v1 and
contradicted "no models of its own"; FTS5 is enough at local scale.

**Cost.** No intent-based search until semantic lands; the `search_tool` signature and its
SQLite home stay valid.

---

## D71 — Boot config schema, managed directory layout and default ports

*2026-12-23*

**Decision.** TOML at `~/.atomic-router/config.toml` (or `--config <path>`), read once at
start; the default contents live in the repo at `config/default.toml`, are embedded in the
binary and written on first boot when the file is absent. Full schema (defaults):
`[listen] data = "127.0.0.1:8787"`, `mcp = "127.0.0.1:8788"`, `admin = "127.0.0.1:8789"`;
`[database] path = "~/.atomic-router/router.sqlite3"`; `[paths] managed_dir =
"~/.atomic-router"`; `[plugins] default = []` (plugin ids, D43); `[timeouts]`, `[limits]`,
`[telemetry]`, `[refresh]` as D59, D68, D77. No embedding keys in v1 (D70). Managed
directory layout: `config.toml`, `router.sqlite3`, `admin.token`, `plugins/<slug>/module.wasm`,
`plugins/<slug>/data/` (preopened as `/data`), `models/` (reserved). Relative paths resolve
against `managed_dir`. There is no other configuration file — everything else is in the
database (D24).

**Why.** "Configurable" named no surface, the managed directory had no path, default ports
were open.

**Cost.** The layout is fixed; moving it is a boot-config edit.

---

## D72 — Aliases: a single-step rename map applied before catalog lookup

*2026-12-23*

**Decision.** `aliases(alias PRIMARY KEY, target, updated_at)` maps a name (incoming
requests and plugin-declared model names) to a canonical bare model name. Semantics:
**rename**. `routing` resolves an incoming name `m` to `alias(m)` if set, else `m`; a
plugin-declared model named `alias` is treated as `target`, so it joins the target's chain
(D18's misnamed-model case). One step only: `aliases_set` requires `target` to be an
existing canonical model name that is not itself an alias key, and `alias != target` (else
400 `invalid_request`); an alias may shadow a real model name — the alias wins. `/v1/models`
lists canonical names only. Admin: `admin_aliases_list`, `admin_aliases_set`,
`admin_aliases_remove`. No provider pinning in v1 (D78).

**Why.** Direction, shadowing and precedence were undefined.

**Cost.** Renaming changes chain membership for all callers; one hop only.

---

## D73 — Settings: descriptors, host delivery, invocation snapshot, hot-swap semantics

*2026-12-23*

**Decision.** A setting descriptor is `{name, kind: string|secret|bool|number|url,
required, default?, description?}`. Values live in `settings.value` as text;
`admin_settings_set` validates the kind (bool `true`/`false`, number decimal, url absolute)
and returns 400 otherwise. Delivery: a module reads its own values through the host import
`get-setting(name) -> option<string>` (secrets included; the operator value, else the
default; `none` if unset) and sees only its own plugin's settings. **Snapshot**:
`provider_host` snapshots the plugin's settings when an invocation starts; the invocation
sees that snapshot for its whole life (in-flight calls keep the old value), new invocations
see the new value after `admin_settings_set` commits (hot-swap, no restart). A required
setting with no value and no default makes `invoke` return `provider-error{status:400,
code:"missing_setting", message:"<name>"}`; failover continues (D56). `admin_settings_list`
masks secrets unless `reveal=true` (D69).

**Why.** Credential delivery and in-flight hot-swap were undefined; the flow's
`invoke(…, credentials)` contradicted the WIT world.

**Cost.** Modules call `get-setting` inside an invocation; all values are strings validated
by kind.

---

## D74 — Standardized models are not exposed as MCP tools in v1

*2026-12-23*

**Decision.** In v1 the MCP server exposes opaque entries as tools, `search_tool`, the 19
admin tools and skills. Standardized-model calls go only through the standardized APIs
(chat, realtime, decision, audio, embedding); the "MCP tools for the standardized models
too" half of D27 is deferred (no defined inputSchema/output mapping had a consumer).
Invariant 8 becomes: MCP tool calls resolve through `catalog` and go to `provider_host`;
admin tools call `control`; `search_tool` reads `catalog`.

**Why.** A second, undefined contract for every model with no journey consumer.

**Cost.** An MCP-only client cannot chat in v1; it can call every opaque tool.

---

## D75 — Tech stack pins: crates and versions; `switchyard-libsy` dropped; normalized payload is router-owned JSON

*2026-12-23*

**Decision.** Exact pins (crates.io, 2026-12-23; research
[spec-closeout-references](./research/2026-12-23-spec-closeout-references.md)): Rust edition
2024 (D1), toolchain pinned in `rust-toolchain.toml`; `tokio` 1.55.0; `axum` 0.8.9 (`ws`
feature) with `tokio-tungstenite` 0.30.0; MCP server `rmcp` 3.17.0 (MCP revision
**2026-07-28**, stateless Streamable HTTP); `rusqlite` 0.44.0 (`bundled`, WAL);
`reqwest` 0.13.5 (rustls); `serde` 1.0.230 / `serde_json` 1.0.157; `uuid` 1.29.3 (v7);
`sha2` 0.11.3; `base64` 0.23.1; `thiserror` 2.0.21; `anyhow` 1.0.105; `tracing` 0.1.45;
`clap` 4.6.10 (`--config` only); `schemars` 1.2.3; `wasmtime` 52.0.0 + `wasmtime-wasi`
52.0.0 (WASI 0.3 async); `wit-bindgen` 0.64.1, `cargo-component` 0.21.1. Switchyard:
`switchyard-protocol` 0.5.0 + `switchyard-translation` 0.5.0 only — `switchyard-libsy` is
dropped (routing is our policy over the catalog; D56), amending D2's crate set. Only
`translation` imports Switchyard. The normalized payload is the router-owned JSON schema in
`spec/provider-contract.md`; Switchyard types never leave `translation`. Status vocabulary
in every doc: **decided** (an ADR) · **tentative** (chosen, not contentious) · **open** (a
ledger row). Version policy: exact `=x.y.z` pins in the workspace `Cargo.toml` and
`Cargo.lock`; bump deliberately.

**Why.** MCP, WebSocket and SQLite crates were unnamed, statuses mixed, and libsy was
pinned unused.

**Cost.** Exact pins mean deliberate bumps; `rmcp` 3.x tracks the stateless MCP revision.

---

## D76 — Data-plane routes and wire-format detection; three chat formats; Bedrock deferred

*2026-12-23*

**Decision.** Listeners: data `127.0.0.1:8787`, MCP `127.0.0.1:8788` (endpoint `/mcp`),
admin `127.0.0.1:8789` (`/api/v1/admin/*`). Data-plane routes:

| method | path | surface | wire format |
| --- | --- | --- | --- |
| POST | `/v1/chat/completions` | chat | OpenAI Chat Completions |
| POST | `/v1/responses` | chat | OpenAI Responses |
| POST | `/v1/messages` | chat | Anthropic Messages |
| POST | `/v1/embeddings` | embedding | OpenAI embeddings |
| POST | `/v1/audio/speech` | audio-tts | OpenAI audio |
| POST | `/v1/audio/transcriptions` | audio-stt | OpenAI audio (multipart) |
| POST | `/v1/decisions` | decision | Decisions API |
| GET | `/v1/models` | models listing | OpenAI shape; Anthropic shape when `anthropic-version` or `x-api-key` is present |
| GET | `/v1/realtime?model=<name>` | realtime | OpenAI Realtime (WebSocket upgrade) |

Anything else → 404 `not_found` in the OpenAI envelope; wrong method → 405. Chat bodies are
`application/json` (415 otherwise); `model` is required (400 `invalid_request`). Amazon
Bedrock Converse stays a Switchyard format but is **not** exposed as a client route in v1
(deferred; needs a SigV4 path). `/v1/models` lists canonical names of all
standardized-surface models (chat, realtime, decision, audio, embedding) — not opaque
entries.

**Why.** The route table and detection rule were missing; Bedrock was listed then dropped
without a word.

**Cost.** Bedrock clients wait for a future route; `/v1/models` shape is header-sniffed.

---

## D77 — Plugin lifecycle: ids, install, update, refresh (lazy and admin), boot defaults

*2026-12-23*

**Decision.** A plugin's stable key is `github:<org>/<repo>:<asset>` or `local:<stem>`; one
installed version per key (D39). The installed id is the full
`github:<org>/<repo>:<tag>:<asset>` or `local:<stem>`. Slug: `github_<org>_<repo>__<asset>`
or `local_<stem>` (lowercase, outside `[a-z0-9._-]` → `_`). **Install**: fetch (GitHub
release asset ≤ 64 MiB) or copy (local absolute `.wasm` path) → validate the component and
call `describe()` (contract `0.1.x`, else `incompatible`) → copy to
`plugins/<slug>/module.wasm` → write record and catalog rows in one transaction → call
`install()`. If `install()` fails: rollback (record, catalog rows, module, new data dir) and
return `install_failed`. **Update** = same key, new tag: replace record and module, keep
`plugins/<slug>/data/`, tool names change only if coordinates change; rollback is
reinstalling the old tag. **Refresh**: `describe()` again, update
models/entries/skills/setting descriptors, keep operator prices (D62) and setting values,
drop rows no longer declared; failure sets `status = 'error'` and keeps the last good
catalog. **Lazy refresh**: on a model/tool lookup miss, `catalog` calls `describe()` on
active plugins whose last describe is older than `refresh_min_interval_ms = 10000`
(single-flight per plugin), rebuilds, retries the lookup once; still missing →
`unknown_model` / not found. **Boot**: for each `[plugins] default` id, install it only if
its key is absent (an installed version is never changed by boot); a failed fetch/install
logs a warning and boot continues (retried next boot or by `admin_plugins_install`). Boot
calls `describe()` on every active plugin.

**Why.** Q51, Q65, Q69, Q70 left install, update, failure and lazy refresh undefined.

**Cost.** Boot touches the network only for missing default plugins; a failed install rolls
back.

---

## D78 — v1 scope, phases, workspace, verification, and non-goals

*2026-12-23*

**Decision.** v1 covers all six standardized surfaces plus MCP (opaque tools, FTS5
`search_tool`, admin tools, skills) and is built in phases P0–P6 (`spec/implementation-plan.md`);
each phase leaves the workspace building and tested. Workspace crates (packages
`atomic-router-<name>`): `atomic-router` (binary `atomic-router`), `config`, `store`,
`telemetry`, `catalog`, `routing`, `translation`, `provider-host`, `ingress`, `mcp`,
`control`, `control-macros`, `shared`, `provider-sdk`, `conformance`; plus `wit/provider.wit`,
`config/default.toml`, `skills/atomic-router/SKILL.md`, `skills/add-a-plugin/SKILL.md`,
migrations under `crates/store/migrations/`. Platforms: macOS arm64 and Linux x86_64;
install with `cargo install --path crates/atomic-router`. Verification (planned, once P0
lands): `cargo check --workspace --all-targets`, `cargo test --workspace`, `cargo clippy
--workspace -- -D warnings`, `cargo fmt --check`, and the conformance run
`cargo test -p atomic-router-conformance` against the test plugin built with `cargo
component build --release -p test-plugin`. Test plan in `spec/implementation-plan.md`. The
name "atomic" means one self-contained unit — one binary, one SQLite store, one wasm host,
no sidecars (Q22). **Non-goals (deferred, not dropped)**: caching/dedup (Q18), budgets and
rate limits (Q41), provider pinning (Q26), reliability re-ordering (Q37), CLI tool runs
(Q35), semantic search + local embedding model (D70), standardized models as MCP tools
(D74), Bedrock Converse client route (D76), async run handles (D66), other git hosts and
rollback commands (Q51: rollback = reinstall the old tag).

**Why.** BL-7/BL-8: no file boundary, phases, test plan or MVP slice.

**Cost.** The deferred list is the honest v1 boundary; each item points to the ADR that
reopens it.

## D79 — Admin auth: the bearer token gates the REST admin listener only; MCP admin tools are any-key

*2026-12-23*

**Decision.** The `Authorization: Bearer <token>` check (`<managed_dir>/admin.token`, D69) is
required on every `/api/v1/admin/*` request and on nothing else. The 19 `admin_*` MCP tools
ride the any-key MCP plane (D15): an agent that can reach `/mcp` reads settings (secrets
masked unless `reveal=true`) and changes configuration without the token. Supersedes the
D69 sentence "other local processes … may not read settings without the 0600 token file"
and states the one rule in architecture §3/§6.3/§10/§11/§12 and `spec/security.md`.

**Why.** D69 promised the token protects configuration while the admin tools on the MCP
plane could call `admin_settings_set` and `admin_settings_list?reveal=true`; the spec
contradicted itself in two files.

**Cost.** The token protects scripts' REST door, not configuration against a local process
that can reach the MCP port — accepted (loopback, single developer).

---

## D80 — Plugin identity: child rows key on `plugin_key`; settings and operator prices survive update and rollback

*2026-12-23*

**Decision.** `plugins.id` is the installed version id
(`github:<org>/<repo>:<tag>:<asset>` | `local:<stem>`); `plugins.plugin_key` is the stable
identity (`github:<org>/<repo>:<asset>` | `local:<stem>`). `settings`, `models`, `entries`
and `skills` reference `plugins(plugin_key) ON DELETE CASCADE` (their `plugin_key` column
replaces `plugin_id`). An **update** (same key, new tag) replaces the `plugins` row's
`id`, `version`, `source_ref`, `sha256`, `contract`, `hosts`, `updated_at` and
`module.wasm`; child rows, setting values, the data directory and operator price edits
(`price_source = 'operator'`) survive; catalog rows are re-derived from the new descriptor
(D62: refresh overwrites `plugin_price` and plugin-sourced prices only). Rollback =
reinstalling the old tag, with the same preservation. `request_attempts.plugin_id` stays
the installed id observed at attempt time (no FK). Amends D77's update bullet and the DDL
in `spec/data-shapes.md` §1.

**Why.** `plugins.id` is re-keyed by an update, and every child table cascaded on it, so an
update would have deleted settings and operator prices.

**Cost.** Catalog joins go through `plugin_key`; the installed id is display/history data.

---

## D81 — Error model closed: last-failure-wins, lifecycle kinds, `code` rule, `total_ms` outcome

*2026-12-23*

**Decision.** `RouterError {kind, status, code, message, details?}`. For every
router-originated error `code = kind`; for `provider_error` `code` is the provider's
`provider-error.code` and `status` the provider's status, message unchanged. Kinds and
statuses (the complete closed set): `invalid_request` 400, `payload_too_large` 413,
`unsupported_media_type` 415, `unauthorized` 401, `unknown_model` 404, `not_found` 404,
`method_not_allowed` 405, `configuration_error` 400, `conflict` 409, `invalid_descriptor`
400, `invalid_skill` 400, `install_failed` 502, `overloaded` 503, `chain_exhausted` 502,
`timeout` 504, `wasm_trap` 502, `provider_error` (provider status), `internal` 500,
`cancelled` 499 (record only). Lifecycle kinds are admin-operation failures (REST: admin
envelope with HTTP status; MCP admin tool: `CallToolResult{isError:true}` with the same
JSON error text); a wrong-contract module is **not** an error kind — it persists a plugin
record with `status = 'incompatible'` and the install operation returns that record (D84).
`details` is an object: `configuration_error {plugin_id, setting}`, `invalid_request
{field?}`, `unknown_model {model, surface}`, `not_found {resource, id}`, `conflict
{mcp_name?|slug?}`, `invalid_descriptor`/`invalid_skill {errors: [string]}`,
`install_failed {stage: fetch|validate|describe|install}`, `overloaded {limit}`,
`timeout {deadline}`; omitted otherwise. `conflict` 409 means a unique catalog key already
belongs to another plugin: a registered `mcp_name` collision (D64) or a `slug` collision;
alias shadowing is legal (D72), so no alias case is in `conflict`.

**Terminal-failure rule (last-failure-wins), for every attempt loop that exhausts its
chain before commit.** The client receives the last attempt's failure in its own kind:
provider error → `provider_error`; attempt deadline (`first_event_ms` or the surface
deadline) → `timeout` 504; wasm trap / `cpu_budget` / memory → `wasm_trap` 502; missing
required setting (module `provider-error` with `status 400, code "missing_setting"`, message
`<setting>`) → `configuration_error` 400; `max_realtime_sessions` → `overloaded` 503;
module protocol failure (undecodable or schema-less result envelope) → `chain_exhausted`
502. `chain_exhausted` is used only when no more specific kind applies. A `total_ms` expiry
before commit is `timeout` 504 (`details {deadline: "total_ms"}`); after commit it is the
wire format's in-protocol error event with code `timeout` (D67). `idle_ms` expiry after
commit is an in-protocol error event with code `timeout`.

**Why.** `timeout` and `wasm_trap` had no producer under D56/§11, lifecycle codes were not
in the model, `code` was undefined and `total_ms` expiry had no outcome.

**Cost.** One mapping table; every loop owner (`ingress`, realtime handler) quotes this
rule verbatim.

---

## D82 — Timeouts scoped per surface, `describe_ms`/`install_ms`, pool and overload; boot config canonical

*2026-12-23*

**Decision.** Boot config is exactly the tables in `spec/data-shapes.md` §2:
`[listen] [database] [paths] [plugins] [timeouts] [limits] [telemetry]` (no `[refresh]`;
`refresh_min_interval_ms` lives in `[limits]`; D71's `[refresh]` mention is superseded).
Unknown keys, bad TOML or bad values fail boot with a message naming the key. Each timeout
has one scope:

| key | default | scope |
| --- | --- | --- |
| `first_event_ms` | 30000 | chat: one attempt, invoke start → first response event (non-streaming: whole attempt); realtime: session open, invoke start → first server event |
| `idle_ms` | 60000 | chat after commit: max gap between response events → in-protocol error |
| `total_ms` | 600000 | every non-realtime logical request: all rounds, attempts and pool-queue wait; expiry → `timeout` 504 before commit, in-protocol error after |
| `decision_ms` / `embedding_ms` / `audio_ms` | 30000 / 30000 / 300000 | the whole attempt of that complete-only surface |
| `tool_run_ms` / `media_ms` | 60000 / 300000 | the whole opaque attempt for `surface = tool` / `media` |
| `realtime_idle_s` / `realtime_max_s` | 300 / 3600 | realtime after open: max gap between events / total session |
| `describe_ms` / `install_ms` | 5000 / 30000 | one `describe()` call / one `install()` hook call |

Queue wait counts only against `total_ms`, never against an attempt deadline; an attempt
deadline starts when the invocation acquires an instance. Realtime sessions are bounded by
`realtime_max_s`/`realtime_idle_s` only (`first_event_ms` bounds the open); `total_ms` and
`idle_ms` do not apply to them. `describe()`, `install()` and `invoke()` all run with
`cpu_budget_ms = 5000` and `memory_mib = 256` per instance; a describe/install trap or
deadline maps to `install_failed` (install) or `status = 'error'` (refresh/boot).

**Pool and overload.** `max_instances = 64` is the global cap on concurrently executing
wasm instances across all plugins (created lazily per plugin, returned reset); further
invocations wait in one global FIFO queue (no bound; `total_ms` bounds the wait). Realtime
sessions pin one instance for their lifetime and count against `max_instances`; at most
`max_realtime_sessions = 16` concurrent sessions; the next one is rejected before upgrade
with HTTP 503 `overloaded` (OpenAI envelope, `details {limit: "max_realtime_sessions"}`).
Invocations are never rejected as `overloaded` — they queue. Aggregate memory ceiling is
64 × 256 MiB = 16 GiB worst case.

**Why.** Two timeout vocabularies had no precedence, `describe`/`install` could hang boot, and
capacity numbers had no overflow behaviour.

**Cost.** More boot keys; queue wait can consume a request's `total_ms`.

---

## D83 — Realtime: usage and cost, rejects before upgrade, pre-commit failure outcome

*2026-12-23*

**Decision.** `GET /v1/realtime` rejects before the upgrade, in the OpenAI error envelope
(realtime is an OpenAI wire format): missing/empty `model` → 400 `invalid_request`; unknown
model (after alias + lazy refresh) → 404 `unknown_model`; `max_realtime_sessions` reached →
503 `overloaded`. After `101 Switching Protocols`, the attempt loop runs until the first
server event (commit point); if every target fails before it, the router sends one OpenAI
Realtime server event `{"type":"error","error":{"type":"server_error","code":"<code>",
"message":"…"}}` and closes 1011 (same shape as a post-commit error). Each attempt is
bounded by `first_event_ms`; a committed session by `realtime_idle_s` / `realtime_max_s`.
**Usage and cost:** `provider_host` owns the realtime usage: it measures committed session
duration in whole seconds → `measures {"seconds": N}`; the ingress realtime handler sums
`usage` blocks of OpenAI Realtime `response.done` events (`input_tokens`,
`output_tokens`, `input_token_details.cached_tokens`) into the token columns (0 when
absent). One `requests` row (kind `realtime`, latency = session duration) plus one
`request_attempts` row (kind `model`, status ok|error|timeout, latency = duration, tokens,
`usage {"measures":{"seconds":N}}`, cost) per session; `telemetry` computes cost from the
effective price (D62). Realtime modules report no usage block (events are verbatim, D58).

**Why.** Realtime was priced in seconds with no usage channel, no attempt row, and its
failure paths around the 101 upgrade were undefined.

**Cost.** Realtime cost is duration-based plus whatever `response.done` reports; a provider
that omits usage is charged for seconds only.

---

## D84 — Contract version predicate, descriptor validation, and the `incompatible` outcome

*2026-12-23*

**Decision.** One predicate: the host accepts only components typed by the WIT package
`atomic-router:provider@0.1.0` (exact; the component-type check is authoritative) **and**
whose `describe().contract` equals `"atomic-router:provider@0.1.0"` exactly. A breaking
change bumps both to `0.2.0`. Wrong-contract install: the module is copied, a `plugins` row
persists with `status = 'incompatible'`, `status_error` names the mismatch, `contract` is
`""` when the type check failed or the returned string otherwise, no catalog rows, no data
directory, `install()` not called; `admin_plugins_install` returns that record (HTTP 200).
The record is skipped by catalog/routing and replaced by reinstalling (update, D80).

Install-time validation is complete and all-or-nothing: `invalid_descriptor` (400) or
`invalid_skill` (400) fail the install with rollback (no row, wasm removed, no data dir)
and `details.errors` lists the violations; a describe trap/timeout is `install_failed`
(stage `describe`); a hook failure is `install_failed` (stage `install`); fetch failure,
size > `max_plugin_bytes`, or not a component is `install_failed` (stage `fetch` or
`validate`). Validation rules (limits):

| item | rule |
| --- | --- |
| counts | ≤ 256 models, ≤ 1024 entries, ≤ 64 settings, ≤ 64 hosts, ≤ 16 skills, ≤ 32 files and ≤ 128 KiB total per skill |
| model | `declared_name` non-empty ≤ 128 chars; surface in `chat\|realtime\|decision\|audio_tts\|audio_stt\|embedding` (`tool`/`media` invalid); unique `(surface, declared_name)`; capabilities from the closed set |
| entry | `kind` in `tool\|media`; manifest `name` non-empty ≤ 128 chars; unique `(kind, name)`; `input_schema` parses as a JSON object; `output_schema`, if present, parses as a JSON object |
| price | `currency == "USD"`; each rule: `measure` non-empty, finite `rate >= 0`, finite `per > 0`; ≤ 64 rules |
| setting | name non-empty and unique; `kind` in the closed set; `default`, if present, validates as its kind (D73) |
| skill | name non-empty and unique; `path` relative, no `..`, no leading `/`; `SKILL.md` present with `name` + `description` frontmatter |
| host | `hostname[:port]`, ASCII `[a-z0-9.-]` hostname (no scheme, path or wildcard), port 1–65535; unique; no port = any port on that host |

**Why.** "Accepts any 0.1.x" contradicted "must equal 0.1.0"; `incompatible` was both
recorded-and-skipped and a rollback; validation rules had no limits.

**Cost.** Every 0.1.x-compatible edit stays 0.1.0; an incompatible install persists one
cleanup-able record.

---

## D85 — Provider contract amendments: WASI imports, naming, representations, payload fixes

*2026-12-23*

**Decision.** The WIT world and payloads in `spec/provider-contract.md` are amended:

- **WASI is imported by the world**: `include wasi:clocks/imports@0.3.0;
  include wasi:random/imports@0.3.0; include wasi:filesystem/imports@0.3.0` (plus the
  `wasi:io` imports they pull), with the single preopen `/data`; no sockets — outbound
  HTTP/WS still only through the host calls.
- The host function `http-request` is renamed **`http-fetch`** (the record keeps the name
  `http-request`); `ws-connect`, `get-setting`, `log`, `now-ms` unchanged. The host moves
  the invocation's address into `invocation.surface`/`entry`; `invocation.entry` is always
  the manifest's `name` (plugin-local).
- `skill-file.contents` is a **`string`** (UTF-8 text), not `list<u8>`; size limits count
  its UTF-8 bytes.
- Descriptor JSON view (admin API): `input_schema` and `output_schema` are **JSON objects**
  (the admin layer parses the WIT string); `catalog` stores serialized JSON text in
  `entries.input_schema`; `mcp` parses it into the object `inputSchema`.
- **Chat `complete`** is exactly one `atomic-router.chat.response/v1` envelope; the
  `response` event row is deleted. Every stream item is a `chat.event/v1` envelope
  `{"schema":"atomic-router.chat.event/v1","type":"start|text_delta|reasoning_delta|tool_call_start|tool_call_delta|usage|finish", ...fields}`; `type` is the discriminator.
- Audio (TTS/STT) is **complete-only** in v1: no stream branch in the flow.
- **Cached tokens:** every module normalizes `input_tokens` = uncached input tokens,
  `cached_input_tokens` = cached input tokens, so total prompt tokens = `input_tokens +
  cached_input_tokens`; cost sums every field as a measure (no subtraction);
  `requests.tokens_in = input_tokens`, `cached_tokens_in = cached_input_tokens`.
  `output_tokens` includes reasoning tokens.
- **Required usage per surface** (else cost is 0 for the missing measure, but the module
  must report): chat/embedding `input_tokens`, `output_tokens`, `cached_input_tokens`
  (0 when none); decision `measures.requests` = 1; audio TTS/STT `measures.seconds`;
  opaque tool/media `measures.calls` = 1; realtime host-measured (D83).

**Why.** The WIT world imported no WASI interface (a module could not reach clocks,
random or `/data`), two identifiers shared the name `http-request`, the JSON view changed
types silently, chat `complete` was defined twice, audio had a stream branch with no
envelope, and cached-token arithmetic under-determined cost.

**Cost.** Contract text and one WIT identifier change before any module exists.

---

## D86 — Catalog state: `described_at`, `entries.sort_price`, one `sort_price` writer, capabilities exposed, reserved names

*2026-12-23*

**Decision.** `plugins` gains `described_at INTEGER NOT NULL` — unix ms of the last
successful `describe()` whose output was written to the catalog (`catalog` writes it on
install, refresh, lazy refresh and boot describe; lazy refresh compares it with
`refresh_min_interval_ms`). `entries` gains `sort_price REAL NOT NULL` (same sentinel
1e30 and canonical usage `{calls: 1}` as models, D62). One pure function
`shared::price::sort_price(surface, &price)` computes the scalar; `catalog` calls it on
every catalog write and `control` calls it on every operator price set/reset, writing the
effective price and scalar together. `capabilities` is exposed in `admin_models_list`
(and the descriptor view). Router-owned MCP tool names (`search_tool`, the 19 `admin_*`)
are reserved: a plugin entry normalizing to one fails install with `conflict` 409.
Hash truncation (D64): `raw` is the **normalized** composite name after lowercasing and
character replacement and before truncation; the result is `raw[..55] + "_" +
sha256_hex(raw)[..8]` — 8 lowercase hex chars of SHA-256 of `raw`. Truncation may drop
`__`; collisions are prevented by the `mcp_name` UNIQUE key + install `conflict`, not by
the `__` convention.

**Why.** Lazy refresh needed a persisted timestamp, `sort_price` had two claimed owners
and no `entries` column, `capabilities` had no reader, and `raw` was undefined.

**Cost.** One column and one small pure function more; capabilities ride admin responses
only (not `/v1/models`).

---

## D87 — Install hook sees declared defaults; operator values when they already exist

*2026-12-23*

**Decision.** `install()` runs after the plugin record, settings descriptors (with
defaults) and catalog rows are written and before the plugin becomes active (D77). On a
fresh install no operator values exist, so `get-setting` returns the declared default or
`none`; on reinstall it returns the operator value if one was set, else the default or
`none`. `install()` must tolerate `none` for every setting (including `required` ones) —
the operator sets values after install; `describe()` still must work with no settings.
`install()` is bounded by `install_ms` and the standard CPU/memory budget (D82).

**Why.** The hook "may read settings" but settings rows keyed by a fresh plugin id could
not carry operator values before it ran.

**Cost.** A plugin that needs a key to validate it during install cannot require it;
it fails at first `invoke` instead (`configuration_error`, D81).

---

## D88 — Transparency qualified; `extensions` everywhere; catalog tools offered to chat models

*2026-12-23*

**Decision.** The transparency promise (D16, D60) is qualified: **top-level** unknown client
fields are preserved in the normalized request's `extensions` object and re-emitted
verbatim only on a **same wire format** round trip; nested unknown fields (e.g. Anthropic
`cache_control`) are dropped; crossing formats emits normalized fields only. Every
normalized request envelope (chat, decision, embedding, audio_tts, audio_stt) carries an
optional `extensions` object (omitted when empty); realtime passes the session object and
events verbatim. To make tool resolution reachable, after decoding a chat request
`ingress` merges catalog entries into the normalized `tools` array: every catalog entry
(kind `tool` or `media`) whose registered `mcp_name` is not already present among the
client's declared tools becomes `{name: mcp_name, description, parameters: <parsed
input_schema>}`, in `mcp_name` ascending order, no cap in v1; client-declared tools are
never altered and a same-name client tool shadows the catalog entry (D35). This merge is
the one addition the router makes to a request body; nothing else is rewritten.

**Why.** "Unknown fields survive" promised nested fields it never kept and only chat had
the object; tool resolution presupposed the model could name catalog tools, which nothing
told it.

**Cost.** Extra tool definitions ride every chat request; clients that declare their own
same-name tool keep control.

---

## D89 — Telemetry invariant bounded: a full queue drops the record and counts it

*2026-12-23*

**Decision.** Invariant 5 is qualified: every client request is handed to `telemetry`, which
writes it asynchronously through the bounded channel (`telemetry_queue = 1024`, D55); when
the channel is full the record is dropped so a request is never blocked. Each drop logs a
WARN (`telemetry: queue full, record dropped`, with the request id) and increments a
process-lifetime dropped counter reported in the daily retention log line.

**Why.** "Every client request is recorded" contradicted D55's documented silent drop.

**Cost.** At high burst rates records can be lost; the counter says how many.

---

## D90 — Tool-resolution invocation addressing: `surface = entry.kind`, `entry = manifest.name`, full opaque envelope

*2026-12-23*

**Decision.** A tool-resolution run (D61) invokes `provider_host` with `surface =
entry.kind` (`tool` or `media`, so the deadline is `tool_run_ms` or `media_ms`), `model =
none`, `entry = manifest.name` (the plugin-local manifest name), and `payload` = the full
`atomic-router.opaque.request/v1` envelope `{"schema":"atomic-router.opaque.request/v1",
"arguments": <parsed tool-call arguments>}`. `request_attempts.entry` records that same
plugin-local `manifest.name` (never the registered `mcp_name`; `plugin_id` identifies the
plugin). Supersedes D61's `surface = tool, entry = mcp name, payload {"arguments": …}`
tuple; the same rule is stated in `spec/provider-contract.md`, the tool-resolution and
mcp-tool-call flows, and architecture §5.1/§7.

**Why.** The flow, D61 and the contract gave three different spellings of the same call.

**Cost.** None; one rule replaces three.

---

## D91 — `routing.plan(surface, model_name)`

*2026-12-23*

**Decision.** `routing.plan(surface, model_name)` is the only signature. It applies the
alias map (D72) to `model_name`, looks up models of that `surface` whose canonical name
matches, and returns the ordered target list `(plugin_id, plugin_key, surface,
declared_name, sort_price)` by `sort_price`, ties by `plugin_id` then `declared_name`
(D62). No model or alias by that name **for that surface** → `unknown_model` 404 (after
one lazy refresh, D77). Every caller passes its surface: chat flows `chat`, realtime
`realtime`, `/v1/decisions` `decision`, audio `audio_tts`/`audio_stt`, embeddings
`embedding`.

**Why.** Models are keyed by `(plugin_key, surface, declared_name)`; `plan(model_name)`
could not know which surface's chain to build or what a wrong-surface name means.

**Cost.** One argument; `routing` stays pure.

---

## D92 — `/v1/decisions` wire request and response carry `model`

*2026-12-23*

**Decision.** The Decisions API (router-defined, D11/D17) is the normalized envelope modulo
`schema` and the request's `model`:

- Request `POST /v1/decisions`: `{"model":"<canonical name>","state":<any JSON>,"questions":[{"id":"...","prompt":"...","options":[{"value":"...","description"?:"..."}]}]}`; missing/empty `model` → 400 `invalid_request`; unknown model for surface `decision` → 404 `unknown_model`. `model` is routing, not payload.
- Module payload: `atomic-router.decision.request/v1` = `{schema, state, questions, extensions?}` (no `model`).
- Response wire: `{"answers":[{"question_id","type":"choice","choice","confidence","probabilities"}],"usage":{"input_tokens","output_tokens","cached_input_tokens"}}` — the normalized `atomic-router.decision.response/v1` with `schema` stripped.
- Errors: Decisions envelope (D67).

**Why.** `/v1/decisions` had no model selector, so it could not be routed or validated.

**Cost.** The decisions wire is one field away from the module payload; `translation`
strips/adds it.

---

## D93 — Admin operation shapes: path keys, flat MCP arguments, one list wrapper, error details

*2026-12-23*

**Decision.** `spec/data-shapes.md` §6 is normative for all 19 operations. Rules: all admin
JSON is snake_case; every list returns `{"items":[...]}` (including `admin_tools_search`);
`search_tool` keeps its `{"results":[...]}` shape. Every path parameter is percent-encoded.
`{plugin_id}` in a path accepts `plugins.id` **or** `plugins.plugin_key` (resolved by id
then key); model price routes address the row's full primary key
`/models/{plugin_id}/{surface}/{declared_name}/price`; tool price routes address
`/tools/{plugin_id}/{kind}/{local_name}/price`. An MCP admin tool takes one flat JSON
argument object whose properties are the union of the operation's path, query and body
fields (same names); it returns the same JSON as the REST body as MCP text content, and a
`RouterError` as `CallToolResult{isError:true}` with the same error JSON text (D81).
Admin REST error envelope: `{"error":{"code","message","details"?}}`; extraction failures
are 400 `invalid_request`. Response item shapes (`Plugin`, `Descriptor`, `Setting`,
`Alias`, `Model`, `ToolEntry`, `Record`, `Attempt`) are defined in data-shapes §6 with
field types and optionality.

**Why.** The 19 operations were names and prose; price routes could not address a row and
list/search wrappers disagreed.

**Cost.** A larger §6; every field is explicit once.

---

## D94 — Implementation boundary: file manifest, crate dependency map, per-phase write allowlist, test doubles and harness

*2026-12-23*

**Decision.** `spec/implementation-plan.md` is extended to an exact boundary: (1) a
repository-relative file manifest for every crate (`Cargo.toml`, `src/*.rs`, `main.rs`,
migrations) and root files (`Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` = 1.100.1,
`.gitignore`, `AGENTS.md`, `README.md`, `wit/provider.wit`, `config/default.toml`, the two
bundled skills); (2) an allowed internal-dependency table (enforced by
`crates/atomic-router/tests/workspace_deps.rs`); (3) a per-phase write allowlist for
P0–P6 (files created or modified in that phase); (4) `crates/test-plugin` is package
`atomic-router-test-plugin` (convention `atomic-router-<name>`, directory `<name>`),
declares a fixed behaviour matrix driven by its settings/inputs, and the integration
harness's boot/port/readiness contract (config `port = 0` accepted; binary logs one
`listening data=<addr> mcp=<addr> admin=<addr>` line; harness parses it, timeout 10 s;
admin token from the managed dir); (5) named test cases per phase, the fake-upstream
endpoints (`/chat`, `/tool`, `/install` on `127.0.0.1:18080`), and the fixture file format
(`crates/conformance/fixtures/<wire_format>/<case>.json`); (6) verification order: build
the test plugin wasm first (`cargo component build --release -p atomic-router-test-plugin`,
artifact path `target/wasm32-wasip2/release/atomic_router_test_plugin.wasm`, overridable
with `ATOMIC_ROUTER_TEST_PLUGIN`), then `cargo test --workspace`, then
`cargo test -p atomic-router-conformance`; `control-macros` (`#[admin_op]`) lands in P1
with the bootstrap operations. Amends D78's crate list and verification order.

**Why.** BL-6/BL-7 left the file boundary crate-level, phase order put `control` before its
macro, the test plan was categories only, and verification could not run in the stated
order.

**Cost.** A precise plan to maintain; every file the implementer may touch is named.

---

## D95 — Surface spelling and JSON naming convention

*2026-12-23*

**Decision.** The canonical surface tokens are `chat`, `realtime`, `decision`,
`audio_tts`, `audio_stt`, `embedding`, `tool`, `media` — in the database, JSON, schema
strings (`atomic-router.audio_tts.request/v1`, `atomic-router.audio_stt.request/v1`),
docs and glossary. In WIT source the enum variants are kebab-case (`audio-tts`,
`audio-stt`) because WIT identifiers are kebab-case; the standard WIT→JSON mapping is
kebab→snake, and **every JSON surface is snake_case** (`declared-name` → `declared_name`,
`input-schema` → `input_schema`). No other spelling is used in prose or code.

**Why.** `audio-tts` (WIT, glossary) and `audio_tts` (DDL, pricing) named the same surface
two ways, and the JSON naming convention was never stated.

**Cost.** WIT syntax stays kebab; one mechanical mapping documented once.

---

## D96 — Supersession index: every superseded or amended clause has one pointer

*2026-12-23*

**Decision.** The log is append-only. This entry is the one index of clauses that a later
ADR supersedes or amends, so a reader landing on an old ADR finds the current rule. One row
per superseded/amended clause:

| earlier clause | superseded / amended by |
| --- | --- |
| D56 exhaustion sentence (timeout or trap → `chain_exhausted`) | D81 (last-failure-wins: `timeout` / `wasm_trap` own kinds) |
| D56 `routing.plan(model_name)` | D91 (`plan(surface, model_name)`) |
| D56 "every attempt gets one `request_attempts` row" for realtime | D100 (one attempt row per attempted target) |
| D57 "`0.1.x` accepted" contract versioning | D84 (exact `0.1.0` predicate) |
| D57 host import `http-request` | D85 (`http-fetch`; the record keeps `http-request`) |
| D57 payload definitions (chat `response` event, audio stream, cached-token reading) | D85 (chat `complete` is the response envelope, `chat.event/v1` only; audio complete-only; cached tokens split) |
| D58 `"session": <json>?` in the realtime payload | D100 (`session` omitted in v1; client uses `session.update`) |
| D59 timeout/budget/limit list, "pooled pre-instantiated instances" | D82 (scoped timeout table, `describe_ms`/`install_ms`, lazily created instances, 503 `overloaded`) |
| D59 `first_event_ms` scope for a realtime open | D82 + D100 (`first_event_ms` runs from the invoke call incl. pool-queue wait) |
| D60/D88 "crossing formats emits only normalized fields" | D103 (the response always encodes into the client's own wire format; `extensions` re-emit on that response) |
| D61 invocation tuple (`surface = tool`, `entry = mcp name`, `{"arguments"}`) | D90 |
| D62 `audio-tts` / `audio-stt` surface spelling | D95 (`audio_tts` / `audio_stt`) |
| D64 `raw` definition and truncation-collision rule | D86 |
| D64 "router-owned names never collide" | D86 (reserved names fail install with `conflict` 409) |
| D65 skill `contents: bytes` | D85 (`string`, UTF-8) |
| D65 `invalid_skill` implied install-only | D84 + D99 (install and refresh) |
| D67 open error-kind list, `configuration_error` details | D81 (closed set, `code` rule, last-failure-wins, `details` shapes) |
| D68 `request_attempts.kind` = `model \| tool` | D105 (adds `media` for a media entry run) |
| D69 admin token gates the admin API | D79 (REST listener only; MCP admin tools any-key) |
| D70 FTS5 columns `(name, description, tags, schema_text)` | D104 (adds `mcp_name`; mapping and query rules recorded there) |
| D70 "rebuilt at boot when row count differs" | D104 (rebuilt unconditionally at boot) |
| D71 `[refresh]` section | D82 |
| D72 alias whose target disappears | D105 (alias stays; resolves to `unknown_model` 404) |
| D73 `admin_settings_set` validates a string only | D102 (`{"value": null}` clears; kind validation skipped) |
| D73 `provider_host` snapshots settings with no allowed read path | D102 (`shared::SettingsSource` trait, `store` implements, composition root injects) |
| D76 `audio-tts` / `audio-stt` surface spelling | D95 |
| D77 contract `0.1.x` | D84 |
| D77 update bullet and DDL keyed on `plugin_id` | D80 |
| D77 lazy refresh ("model/tool lookup miss", no validation outcome) | D99 (tool miss refreshes; refresh validation failure keeps the last good catalog, sets `status = error`, admin refresh returns 400) |
| D77/D84 install-hook failure rollback (fresh install only) | D99 (update hook failure restores the previous record, module and catalog rows) |
| D78 crate list and verification order | D94 |
| D83 realtime attempt-row cardinality and token summation | D100 (attempt row per attempted target; `tokens_in = input_tokens − cached_tokens`) |
| D86 attribution of the FTS mapping/query and skill URI rules | D104 (recorded there; D86 keeps `described_at`, `entries.sort_price`, the `sort_price` writer, capabilities, reserved names, `raw`) |
| D86 `entries.sort_price` with no reader | D105 (`admin_tools_list` orders by it) |
| D88 "crossing formats" clause | D103 |
| D94 per-phase write allowlist, manifest, dependency map, verification | D97 (complete P0 workspace, standing wiring rule, phase moves, `conformance` → `translation`, validator in `shared::validate`) |
| D94 test doubles, harness, fixtures, named-test coverage | D98 |
| D94/D75 remaining pins (`getrandom`, `tracing-subscriber`, `tempfile`, `axum multipart`, toolchain `1.100.1`) | D106 |
| D28/D50 semantic-search half | D70 (already stated in D70) |
| D82 "bad values" (no validation rules) | D101 (boot config validation is total) |
| D88 "realtime passes the session object and events verbatim" | D100 + D108 (no session object; events verbatim) |
| D95 "No other spelling is used" | D105 (`mimeType` exception) |
| D103 "Realtime passes session JSON verbatim" | D108 (OpenAI Realtime events verbatim; D100 removed the session) |
| D105 "`not_found` covers ... model rows, undeclared settings" (omits tool rows) | D109 (unknown admin tool row is `not_found`; an MCP tool name is `-32602`) |
| D84 "descriptor rules → invalid_descriptor" covering skill counts / `mcp_name` collisions | D108 (skill count/size → `invalid_skill`; `mcp_name` conflicts → `conflict` 409) |
| D93 `admin_plugins_install` body `{"source"}` | D107 (optional `settings` map, written pre-hook) |
| D98 test doubles (per-test `upstream_url`, plugin-wide `behavior`, fixture recipe) | D107 (install settings, chat-only `behavior` + response queue, feature-built fixture) |
| D99 `install_ms` bound on the GitHub fetch and refresh validation outcome | D109 (`install_ms` shared with the hook; refresh describe trap/timeout → 200 `Plugin` `status = error`) |
| D128 Jobs API plugin (`crates/provider-jobs`, seven `jobs_*` tools) | D130 (plugin removed; the Jobs API is the `jobs` skill on the Hirebase tools) |

**Why.** Review #3 M-19/M-20: later ADRs changed earlier rules without naming them, so a
reader following a D56/D57/D59/D77 citation saw the superseded rule as current, and D70's
rebuild clause contradicted the spec.

**Cost.** One index to maintain whenever an ADR is superseded.

---

## D97 — Workspace, phases, dependency map and verification corrected

*2026-12-23*

**Decision.** `spec/implementation-plan.md` is made satisfiable (amends D94):

- **P0 is the complete workspace skeleton.** The root `Cargo.toml` lists all 16 crates;
  P0 creates every crate's `Cargo.toml` and a minimal `src/lib.rs` (the `ingress`, `mcp`
  and `control` stubs are 404/405 routers), the full `shared`, `config`, `store` code (incl.
  `migrations/0001_init.sql`), `config/default.toml`, and
  `crates/atomic-router/{Cargo.toml,src/main.rs,src/lib.rs,tests/harness.rs,tests/p0_boot.rs}`.
  `README.md` is created/modified in P0. `shared` has eight files: `lib.rs`, `error.rs`,
  `surface.rs`, `price.rs`, `naming.rs`, `validate.rs`, `settings.rs` and `Cargo.toml`.
- **Standing wiring allowance (every phase).** Any phase may edit a crate's `Cargo.toml`
  and `src/lib.rs`/`src/main.rs` to declare, expose or wire files that phase creates, the
  composition root's `crates/atomic-router/src/{main.rs,lib.rs}`,
  `crates/atomic-router/tests/harness.rs`, `crates/atomic-router/tests/support/**` and
  `Cargo.lock`. No other file is touched outside a phase's row.
- **Phase moves.** `crates/control/src/settings.rs` lands in P1 (P2 tests arrange settings
  through the admin REST API); `crates/catalog/src/refresh.rs` and its lazy path land in
  P2 (`p2_unknown_model` needs them); P5 also lists `crates/ingress/src/routes.rs` and
  `crates/provider-host/src/invoke.rs`.
- **Dependency map.** `conformance` may depend on `shared`, `provider-host` **and
  `translation`** (golden-fixture comparison). The D84 descriptor validator is
  `shared::validate` (pure checks over the descriptor JSON view, used by `catalog`
  install/refresh and `conformance`); the settings snapshot source is
  `shared::settings::SettingsSource` (D102). Neither adds an edge: `catalog`,
  `conformance`, `store` and `provider-host` already may depend on `shared`.
- **Verification.** The six-command order holds from P6. Per phase: P0 runs
  `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`,
  `cargo check --workspace --all-targets` and `cargo test --workspace`; P1–P5 build the
  test plugin (`cargo component build --release -p atomic-router-test-plugin`) before
  `cargo test --workspace`; P6 runs all six commands.
- **Conformance CLI.** `cargo run -p atomic-router-conformance -- <plugin.wasm>` (or
  `--plugin <path>`) runs the contract matrix, prints one line per check, exits 0 when all
  pass and 1 otherwise; library entry `conformance::run(path) -> Report`;
  `crates/conformance/tests/run_test_plugin.rs` calls the library on the built test-plugin
  wasm.
- **Fixture directory tokens** are the canonical wire formats: `openai_chat`,
  `openai_responses`, `anthropic_messages`.

**Why.** Review #3 BL-1: the 16-member workspace had 7 crates at P0, `config/default.toml`
was P1-only, `README.md` was in no phase, later phases could not declare their modules and
`conformance` could not read `translation`; the verification claim "from P0 on" was false
(M-16, M-17).

**Cost.** P0 is bigger; every phase may touch its own wiring files.

---

## D98 — Test doubles, harness, fixtures and named tests corrected

*2026-12-23*

**Decision.** Amends the D94 test boundary in `spec/implementation-plan.md`:

- **Fake upstream** lives in `crates/atomic-router/tests/support/mod.rs`: one shared axum
  server per test binary bound once on `127.0.0.1:0` (OS-assigned port, `OnceLock`); each
  test registers a base path `/t/<id>` and sets the test plugin's `upstream_url` to
  `http://127.0.0.1:<port>/t/<id>`; per-test response tables sit behind a mutex (no shared
  mutable state across parallel tests). Under the base path it serves `GET /install` → 200
  `{}` (500 toggles hook failure), `POST /{surface}` for the canonical surface tokens
  (`chat`, `decision`, `embedding`, `audio_tts`, `audio_stt`, `tool`, `media`) → a canned
  envelope named for the surface (`atomic-router.chat.response/v1`,
  `atomic-router.decision.response/v1`, `atomic-router.embedding.response/v1`,
  `atomic-router.audio_tts.response/v1`, `atomic-router.audio_stt.response/v1`, and
  `atomic-router.opaque.response/v1` for `tool` and `media`) or a chat event stream,
  recording the received payload; `GET /realtime` accepts the module's WS. It also serves
  the GitHub-release-asset path for the offline update test (D99).
- **Test plugin** descriptor gives every model and entry a non-zero price rule (chat
  `input_tokens` 1.0 / `output_tokens` 2.0 per 1000; embedding `input_tokens` 1.0 per
  1000; decision `requests` 0.01 per 1; `audio_tts`/`audio_stt`/`realtime` `seconds` 0.01
  per 1; `echo` and media `image` `calls` 0.01 per 1) so cost assertions work in P2/P5;
  `invoke` first checks the required `api_key` and returns
  `provider-error{status:400, code:"missing_setting", message:"api_key"}` when it is
  unset/none (the `missing_setting` behaviour), then dispatches on `behavior`; it forwards
  to `POST {upstream_url}/{surface}` with the canonical token.
- **Harness contract**: valid boot-config keys — `[listen] data = "127.0.0.1:0"`,
  `mcp = "127.0.0.1:0"`, `admin = "127.0.0.1:0"`, temp `[database] path`, and per-test
  overrides as schema keys (`tool_rounds = 1`, `total_ms`, `first_event_ms`); sets
  `ATOMIC_ROUTER_GITHUB_BASE_URL` for the child; repo-relative paths resolve from
  `CARGO_MANIFEST_DIR/../..`; reads **stderr** for the readiness line
  `listening data=<addr> mcp=<addr> admin=<addr>` (logged once after all boot work,
  D105); reads `admin.token`; kills the child on drop.
- **Fixtures**: directories `openai_chat`, `openai_responses`, `anthropic_messages` (D95);
  `fixtures/wasm/incompatible.wasm` is the test-plugin source built against the 0.1.0 WIT
  package with descriptor `contract = "atomic-router:provider@0.2.0"` (the describe-string
  mismatch branch of D84; the stored `contract` is that string; the type-check branch
  stores `""`).
- **Named tests** added: `p0_config_invalid_value_rejected`,
  `p1_install_update_hook_failure_rolls_back`, `p2_http_errors` (413/415/405/404
  envelopes), `p2_models_listing` (OpenAI and Anthropic shapes, dedup, order, empty-list
  nulls); `p4_admin_errors` names the 409 cases (reserved name, same-descriptor `mcp_name`
  collision, slug collision).

**Why.** Review #3 M-14, N-5, N-27, N-31, N-32, N-33, N-39, N-40: the fake upstream
endpoints contradicted the surface tokens and had no file, the shared port raced,
`port = 0` was not a config key, the test plugin had no model prices or `missing_setting`
behaviour, and the new named tests were missing.

**Cost.** Tests set `upstream_url` per test; one extra test-support module.

---

## D99 — Plugin lifecycle: lazy refresh on a tool miss, refresh validation, update hook rollback, GitHub fetch

*2026-12-23*

**Decision.** Amends D77/D84:

- **Lazy refresh on a tool lookup miss.** A `tools/call` name miss on an active plugin
  whose `described_at` is older than `refresh_min_interval_ms` triggers the same
  single-flight `describe()` + rebuild as a model miss, and retries the lookup once; still
  unknown → JSON-RPC `-32602`. `tools/list` and `search_tool` never trigger lazy refresh
  (they read the snapshot). D77's "model/tool lookup miss" is now defined.
- **Validation runs on every describe result (install, refresh, lazy refresh).** On
  refresh (admin or lazy) a descriptor/skill validation failure keeps the last good
  catalog and `described_at` unchanged, sets `status = 'error'` with `status_error`
  naming the violations, and the admin `admin_plugins_refresh` returns 400
  `invalid_descriptor` / `invalid_skill` with `details.errors`. A successful refresh sets
  `status = 'active'` and clears `status_error`. (Install keeps D84's rollback semantics.)
- **Update hook failure rollback.** On a reinstall (update, D80) a failing `install()`
  (provider-error, trap or timeout) restores the previous plugin record (`id`, `version`,
  `source_ref`, `sha256`, `contract`, `hosts`, `updated_at`), the previous `module.wasm`
  and the previous catalog rows; child rows, setting values, the data directory and
  operator prices stay (D80); the operation returns `install_failed` (stage `install`).
- **GitHub fetch contract.** A GitHub plugin asset is fetched with HTTP GET from
  `https://github.com/<org>/<repo>/releases/download/<tag>/<asset>` (redirects followed,
  bounded by `install_ms`, ≤ `max_plugin_bytes`); the environment variable
  `ATOMIC_ROUTER_GITHUB_BASE_URL` replaces the `https://github.com` prefix, which lets the
  harness point `p1_install_update_keeps_state` at the fake upstream offline.

**Why.** Review #3 M-6, M-7, M-13, M-18: the MCP tool-call flow answered `-32602` without
D77's refresh, refresh validation had no outcome, update hook rollback was undefined, and
the GitHub URL/seam did not exist.

**Cost.** A failing refresh is visible as `status = error`; the env var is test/operator
override only.

---

## D100 — Realtime amendments: attempt rows per target, open deadline, token convention, session payload

*2026-12-23*

**Decision.** Amends D83/D82/D58:

- **One `request_attempts` row per attempted target** during the realtime open, in
  occurrence order (`attempt_index` 0-based); the winning attempt carries committed
  duration, `usage {"measures":{"seconds":N}}`, tokens and cost; failed open attempts
  carry their status, latency and error. One `requests` row per session (kind `realtime`,
  latency = session duration).
- **`first_event_ms` for a realtime open starts at the `invoke` call and includes
  pool-queue wait** (the open can wait behind a full instance pool). `total_ms`/`idle_ms`
  still do not apply to realtime; after open the session is bounded by
  `realtime_idle_s`/`realtime_max_s`. Boot config requires
  `max_realtime_sessions <= max_instances` (D101).
- **`response.done` usage obeys the D85 convention**: OpenAI Realtime `input_tokens` is
  the total prompt incl. cached, so the handler records
  `tokens_in = input_tokens − input_token_details.cached_tokens` (clamp 0),
  `cached_tokens_in = input_token_details.cached_tokens`, `tokens_out = output_tokens`
  (summed over `response.done` events).
- **The realtime request payload has no `session` object in v1**:
  `{"schema":"atomic-router.realtime.session/v1","model":"<declared>"}`; the client
  configures the session with a `session.update` client event after open.
- `docs/architecture.md` §7 states the realtime usage/cost channel (the D83 rule and this
  ADR's fix).

**Why.** Review #3 M-2, M-3, M-4, M-5, M-22: a failover before the first server event
produced two invocations under one attempt row; a queued open had no deadline; cached
input was double-counted; the `session` object had no producer; and §7 never carried D83.

**Cost.** A failed open target leaves an attempt row; realtime `tokens_in` differs from
the raw OpenAI field by the cached amount.

---

## D101 — Boot config validation: ranges, syntax and cross-field limits

*2026-12-23*

**Decision.** Boot config validation is total (amends D82: its "bad values" get rules):

- Keys absent from the file take their default shown in `spec/data-shapes.md` §2; unknown
  keys, bad TOML or a value violating a rule fail boot with a message naming the key.
- `[listen] data`, `mcp`, `admin`: `host:port` strings, non-empty host, port 0..=65535
  (port `0` = OS-assigned); two listeners may not share the same non-zero `host:port`.
- `[database] path` non-empty; `[paths] managed_dir` absolute or `~`-rooted, non-empty;
  `[plugins] default` an array of plugin-id strings (`github:<org>/<repo>:<tag>:<asset>`
  or a local absolute `.wasm` path).
- Timeouts: every value > 0 (`realtime_idle_s`, `realtime_max_s`, `describe_ms`,
  `install_ms` included).
- Limits: `max_instances >= 1`; `max_realtime_sessions` in `1..=max_instances`;
  `body_limit_bytes`, `max_plugin_bytes`, `telemetry_queue`, `memory_mib`, `tool_rounds`,
  `cpu_budget_ms` >= 1; `refresh_min_interval_ms >= 0`.
- `[telemetry] retention_days >= 0` (0 = keep forever).
- Add named test `p0_config_invalid_value_rejected` (a zero timeout and
  `max_realtime_sessions > max_instances` exit non-zero naming the key).

**Why.** Review #3 M-8: zero/negative timeouts, zero limits, `[listen]` syntax and the
session/instance relationship were undecided.

**Cost.** A few boot-time checks; all defaults valid.

---

## D102 — Settings: `{"value": null}` clears a value; snapshot delivered through `shared::SettingsSource`

*2026-12-23*

**Decision.** Amends D73:

- **Unset.** `admin_settings_set` accepts `{"value": "…"}` (validated as the setting's
  kind, D73) **or `{"value": null}`**, which clears the operator value to `NULL` (the
  documented unset state: use the default) without kind validation. `Setting.value` is
  then `null`. An undeclared setting name is 404 `not_found`.
- **Snapshot mechanism.** `shared::settings::SettingsSource` is a trait
  `fn snapshot(&self, plugin_key: &str) -> SettingsSnapshot` (name → value text, operator
  value else default, unset omitted). `store` implements it; the composition root
  (`atomic-router`) constructs the source and injects it into `provider_host`.
  `provider_host` takes one snapshot per invocation when the invocation starts (before
  queueing) and uses it for the whole invocation, including `get-setting` and the
  `install()` hook; new invocations see new values. No new crate edge: `store` and
  `provider-host` already depend on `shared`.

**Why.** Review #3 M-9, M-10: `NULL = unset` was unreachable, and no allowed crate could
hand settings values to `provider_host` under the dependency allowlist.

**Cost.** `provider_host` holds a trait object; one extra `shared` module.

---

## D103 — `extensions` are re-emitted on the response of the route that carried them

*2026-12-23*

**Decision.** Amends D60/D88: the router always encodes the response back into the
client's own wire format, so there is no cross-format response path. Unknown **top-level**
client fields are captured in the normalized request's `extensions` object and re-emitted
on the response to that request (same-format round trip is the only case); nested unknowns
are dropped. Realtime passes session JSON verbatim and the opaque envelope carries only
`arguments` — neither carries `extensions`; the five translated surfaces (chat, decision,
embedding, audio_tts, audio_stt) do. The `p3_extensions` test asserts the top-level field
is kept and nested unknowns are dropped (the cross-format branch is removed).

**Why.** Review #3 M-15: the normalized boundary has no module-side wire format, so a
"cross-format round trip" could never be arranged or observed.

**Cost.** One branch removed; the promise is simpler and testable.

---

## D104 — FTS5 index, `search_tool` query and skill URIs recorded

*2026-12-23*

**Decision.** The FTS5 and skill-URI rules previously attributed to D86 are recorded
here (amends D70 and D86; D86's text is unchanged):

- **`entries_fts`** is `fts5(mcp_name, name, description, tags, schema_text,
  tokenize='unicode61')`: `mcp_name = entries.mcp_name`, `name = entries.local_name`,
  `description = entries.description`, `tags = entries.tags` joined with spaces,
  `schema_text = entries.input_schema` text. Synced in the same transaction as `entries`
  and **rebuilt unconditionally at boot** (DELETE + repopulate from `entries`, one
  transaction) — supersedes D70's "rebuilt at boot when its row count differs".
- **`search_tool` query**: split `query` on whitespace, wrap each term as an FTS5 quoted
  phrase (double `"` inside a term), AND them; empty/whitespace query → `{"results":[]}`;
  `limit` default 10, outside 1..50 clamped; ranked by `bm25(entries_fts)` ascending
  (`score` = raw bm25), ties `mcp_name` ascending; `name` is the registered `mcp_name`.
- **Skill URIs**: root `skill://<owner>/<skill>`, files
  `skill://<owner>/<skill>/<path>`, `<owner>` is `router` (bundled) or the plugin slug;
  `skills/get` takes the root URI; skill names are unique per owner. Bundled skills
  (`atomic-router`, `add-a-plugin`) are embedded in the binary and are **not rows** in
  `skills`; `skills.plugin_key` holds only plugin skills.
- `docs/architecture.md` §6.3's bm25 column list names `mcp_name` too.

**Why.** Review #3 M-20, N-15, N-23: D86 did not contain these rules, D70 still said
"rebuilt when the row count differs", and bundled skills appeared to need a plugin row.

**Cost.** FTS rebuild is unconditional (cheap at local scale); one wording rule for skills.

---

## D105 — Data-shape and admin clarifications

*2026-12-23*

**Decision.** Small rules settled so `spec/data-shapes.md` has no ambiguity (amends D68,
D72, D86 and D95 where they meet these cases):

- **`conflict` 409** covers: a registered `mcp_name` or plugin `slug` belonging to another
  plugin; two entries of one descriptor normalizing to the same `mcp_name` (validation
  requires unique `(kind, name)` and unique normalized `mcp_name` across the descriptor's
  entries); and an `mcp_name` normalizing to a reserved router name (`search_tool`,
  `admin_*`). Alias shadowing stays legal (D72).
- **`timeout.details.deadline`** is a closed vocabulary: one of the `[timeouts]` keys
  (`first_event_ms`, `idle_ms`, `total_ms`, `tool_run_ms`, `media_ms`, `decision_ms`,
  `audio_ms`, `embedding_ms`, `realtime_idle_s`, `realtime_max_s`).
- **`request_attempts.usage`** is always the JSON object `{"measures": {…}}` (the DDL
  comment matches D83's shape). **`request_attempts.kind`** is `model | tool | media` —
  an opaque entry run records its entry kind (`tool` or `media`).
- **Request aggregation**: `requests.tokens_in`/`tokens_out`/`cached_tokens_in`/`cost_usd`
  are the sums over its attempt rows; `attempts` is the number of attempt rows; `status`,
  `http_status`, `error_code` and `error_message` are the terminal outcome.
- **Dangling alias**: an alias whose target model disappears (remove/refresh) stays stored
  and resolves to `unknown_model` 404 until removed or re-pointed (setting a new alias
  still requires an existing canonical target).
- **`admin_records_list`**: order `started_at DESC, id DESC`; `before` is the cursor
  `"<started_at>:<id>"` (the last item of the previous page), exclusive under that order.
  **`limit`** out of range is clamped to its bounds (`admin_tools_search` 1..50,
  `admin_records_list` 1..500); non-integer → 400 `invalid_request`. The `plugin_id?`
  query filter of `admin_settings_list` accepts `plugins.id` or `plugins.plugin_key`, like
  every `{plugin_id}` path parameter.
- **Admin edge cases**: `admin_settings_set` on an undeclared setting name → 404
  `not_found`; `admin_plugins_refresh` on an `incompatible` plugin returns the record
  unchanged (200, no describe); refresh on an `error` plugin re-describes and on success
  sets `status = active` and clears `status_error` (D99).
- **Readiness line** `listening data=<addr> mcp=<addr> admin=<addr>` is logged once at
  the end of bootstrap, after `[plugins] default` install and the describe of active
  plugins; logs go to **stderr**; the host `log` import writes to the router's tracing
  log at the given level tagged with the calling plugin.
- **`entries.sort_price`** has a reader: `admin_tools_list` orders items by `sort_price`
  ascending, ties `mcp_name` ascending.
- **`not_found`** does not list "or tool": an unknown MCP tool name is JSON-RPC `-32602`
  (after the D99 retry); `not_found` covers routes, records, plugins, aliases, model rows,
  undeclared settings.
- **`overloaded` details** is `{limit: string}` with value `"max_realtime_sessions"`.
- **`mimeType` exception**: MCP content blocks in `atomic-router.opaque.response/v1` are
  passed through verbatim to `CallToolResult`, so `mimeType` keeps MCP's camelCase
  spelling — the sole exception to D95.
- **`#[admin_op]` description**: the annotated function's doc comment is the MCP tool
  `description` (required, non-empty).
- **`incompatible` sentinels**: `described_at = 0`, `hosts = '[]'`; the module is copied
  to `plugins/<slug>/module.wasm`, no data dir, no catalog rows, hook not run.
- **First-boot config path**: the embedded default is written at the effective config
  path (`--config <path>` if given, else `~/.atomic-router/config.toml`), parents created.
- **`incompatible.wasm` fixture** exercises the describe-string mismatch branch (D98).

**Why.** Review #3 N-8, N-11, N-12, N-13, N-14, N-16, N-17, N-18, N-19, N-21, N-24, N-25,
N-26, N-34, N-35, N-36, N-38, N-41.

**Cost.** One ADR of small clarifications; no shape grows.

---

## D106 — Remaining dependency pins and their sources

*2026-12-23*

**Decision.** The pins D75/D94 did not name are recorded here (extends D75), from the
2026-12-23 research notes: Rust toolchain **1.100.1** (`rust-toolchain.toml`); `axum` 0.8.9 with the `ws`
**and `multipart`** features plus `tokio-tungstenite` 0.30.0; `reqwest` 0.13.5 (rustls);
`getrandom` 0.4.4 (admin token); `tracing-subscriber` 0.3.24; `tempfile` 3.27.0 (dev);
`reqwest` and `tokio-tungstenite` as test clients. Every exact `=x.y.z` pin lives in the
workspace `Cargo.toml` with `Cargo.lock` committed; sources are research
[spec-closeout-references](./research/2026-12-23-spec-closeout-references.md) and
[spec-closeout-additions](./research/2026-12-23-spec-closeout-additions.md). The tech-stack
tables in `docs/architecture.md` §14 and `spec/L4-tech.md` mark these `decided` and cite
this ADR.

**Why.** Review #3 N-7: toolchain `1.100.1`, `getrandom`, `tracing-subscriber`, `tempfile`
and `axum multipart` were backed only by a research note or another ADR, and the
architectural §14 did not cite `spec-closeout-additions`.

**Cost.** Three small crates and one feature pinned in the ADR log; no new decision.

---

## D107 — Test doubles and harness: install settings, incompatible fixture, scripted upstream, conformance host

*2026-12-23*

**Decision.** Closes the review-#4 test-double seam in `spec/implementation-plan.md`
(amends D98/D99):

- **Install request settings (B-1).** `admin_plugins_install` accepts an optional `settings`
  map beside `source`: `{"source": "…", "settings"?: {"<name>": "<string value>"}}`. The
  values are validated against the described descriptor's settings (unknown name or bad
  kind → 400 `invalid_request`, `details.field`) and written in the same pre-hook
  transaction as the plugin record, descriptors and catalog rows, so a fresh install's
  `install()` sees them through `get-setting` (else the declared default or `none`). They
  obey the normal rollback: a fresh install that fails discards them; an update that fails
  restores the previous values. An `incompatible` install ignores the map. Every
  test-plugin install passes its per-test `upstream_url`
  (`http://127.0.0.1:<port>/t/<id>`) this way; the declared default
  `http://127.0.0.1:18080` is never relied on.
- **`incompatible.wasm` fixture (B-2).** `test-plugin` gains a cargo feature `incompatible`
  (default off): when on, `describe().contract` returns `"atomic-router:provider@0.2.0"`
  while the module is still compiled against the 0.1.0 WIT package (the describe-string
  mismatch branch of D84). The fixture is built and committed in P1 (not P6) by
  `cargo component build --release -p atomic-router-test-plugin --features incompatible &&
  cp target/wasm32-wasip2/release/atomic_router_test_plugin.wasm
  crates/conformance/fixtures/wasm/incompatible.wasm`; step 4's normal build then restores
  the good plugin wasm. No new source file: the feature lives in the existing
  `crates/test-plugin/src/lib.rs` + `Cargo.toml`.
- **Per-test response queue and chat-only `behavior` (M-5).** The fake upstream's response
  table is a per-test, per-surface queue of canned responses behind a mutex (default: the
  surface's canned envelope); a test scripts sequences (e.g. chat `tool_call` then final
  text) and overrides one surface (e.g. a `tool` opaque response with `is_error: true`).
  `behavior` overrides apply to `surface = chat` only; every other surface (including
  `tool` and `media`) always forwards to the response table. The `missing_setting` check
  runs for every `invoke`.
- **Conformance kit host (M-6).** `conformance::run(path)` starts an in-process stub HTTP
  server on `127.0.0.1:0` and a static settings snapshot: every `url`-kind setting →
  `http://127.0.0.1:<port>/kit`; every other required setting → a kind-valid placeholder
  (`secret`/`string` `"conformance"`, `bool` `"true"`, `number` `"1"`); optional settings
  absent (defaults apply). The stub serves under `/kit`: `GET /kit/install` 200 `{}`,
  `POST /kit/chat` a canned chat event stream, `POST /kit/tool` a canned
  `atomic-router.opaque.response/v1`, other surfaces their canned envelopes (the test
  plugin's `hosts: ["127.0.0.1"]` allows it). Checks: contract predicate, descriptor
  validation (`shared::validate`), `describe`, `install`, a chat stream (a fixed
  `atomic-router.chat.request/v1` with one user message and `stream: true`, events valid
  ending in `finish`), an opaque tool call (`surface = tool`, `entry` = the first tool
  entry's manifest name, arguments `{}`), an error return (a chat invoke with every
  required setting omitted → `provider-error`; the test plugin returns `missing_setting`;
  a plugin with no required settings passes on a valid result), and budgets.
- **P1 operator price (M-7).** `p1_install_update_keeps_state` writes the operator price
  directly through `store` on the `test-chat` model row (`price` + `price_source =
  'operator'`); the price admin ops land in P4.
- **Realtime path (N-8).** The test plugin opens realtime with `ws-connect` to
  `{upstream_url}/realtime` (the canonical token, scheme `ws`, no POST); the fake
  upstream's `GET /realtime` accepts it.
- **Harness and verification (N-18, N-21, N-22).** `p2_unknown_model` sets
  `refresh_min_interval_ms = 0` (a harness override). `rust-toolchain.toml` pins channel
  `1.100.1` with `components = ["rustfmt", "clippy"]`; the two guest crates
  (`atomic-router-provider-sdk`, `atomic-router-test-plugin`) build for `wasm32-wasip2`
  only, so host commands exclude them (`--exclude …`) and step 4 builds them. The P0
  stubs answer 404/405 with their listener's envelope: OpenAI for `ingress`, admin
  `{"error":{…}}` for `control`, and JSON-RPC
  `{"jsonrpc":"2.0","id":null,"error":{"code":-32601,"message":"…"}}` for `mcp`.

**Why.** Review #4 B-1, B-2, M-5, M-6, M-7, N-8, N-18, N-21, N-22: a fresh test-plugin
install could not reach the per-test fake upstream, the incompatible fixture had no
producer or phase, one plugin-wide `behavior` could not stage the P3 tool loop, the kit had
no host environment, and the P1 test had no price writer.

**Cost.** One optional field on `admin_plugins_install`, one cargo feature, one stub server
in the kit; no new source file.

---

## D108 — Provider contract clarifications: conflict kinds, realtime wording, extensions, validation rules

*2026-12-23*

**Decision.** `spec/provider-contract.md` corrected (amends the D88/D103 wording and
D84/D86/D105 details):

- **Conflict vs invalid_descriptor (M-1).** Descriptor rules → `invalid_descriptor` 400,
  skill rules → `invalid_skill` 400, both with `details.errors`; the two `mcp_name`
  conflict rules (reserved router name; same-descriptor collision) fail with `conflict`
  409 and `details.mcp_name`. On refresh the same kinds apply (admin refresh returns 400
  or 409).
- **Realtime wording (M-2).** "Realtime passes the session object/session JSON verbatim"
  is replaced by "Realtime passes OpenAI Realtime events verbatim" (D100 removed the
  session object); `extensions` still excludes realtime and opaque calls. D88's clause is
  pointed at D100 by D96.
- **Streaming `extensions` (N-15).** Unknown top-level client fields are re-emitted on the
  non-streaming response object and, for a stream, on every emitted SSE event/chunk
  object.
- **`start` event (N-19).** `chat.event/v1` `start` (canonical model name) is synthesized
  by `translation` from the routing canonical name; the module does not emit it (a
  module-emitted `start` is ignored).
- **Skill limits (N-14).** ≤ 16 skills per descriptor, ≤ 32 files and ≤ 128 KiB per skill
  are skill rules → `invalid_skill` 400; model/entry/setting/host counts stay
  `invalid_descriptor`.
- **Host allowlist (N-20).** A bare host and `host:port` entry for the same hostname may
  not both appear (a bare host matches every port); two distinct `host:port` entries for
  one hostname are allowed.
- **Hygiene (N-1, N-3).** Review-round id `MJ-18` removed; the `log` doc comment moved
  onto `log`.

**Why.** Review #4 M-1, M-2, N-1, N-3, N-14, N-15, N-19, N-20: one violation had two
error kinds, the extensions paragraph still described a removed session object, and four
rule ambiguities.

**Cost.** No shape changes.

---

## D109 — Refresh outcome, install_ms budget, record and admin semantics

*2026-12-23*

**Decision.**

- **Admin refresh outcome (M-3).** `admin_plugins_refresh` returns 200 `Plugin` for a
  describe trap/timeout (the record has `status = 'error'` with `status_error`, the last
  good catalog and `described_at` kept), exactly like a lazy refresh; validation failures
  return 400 `invalid_descriptor`/`invalid_skill` and a `mcp_name` conflict 409, also with
  `status = 'error'`. `install_failed` 502 is install-only (`details.stage` ∈ `fetch`,
  `describe`, `install`; the `validate` stage is dropped).
- **`install_ms` scope (M-4).** `install_ms` bounds one install operation: the GitHub asset
  fetch (if any) and the `install()` hook call share the one budget.
- **Record column semantics (N-12, N-13).** `request_attempts.http_status` is the
  `provider-error.status` when the attempt failed with a provider error, else NULL.
  `requests.http_status` is the HTTP status returned to the client (101 for an upgraded
  realtime session; NULL for `mcp_tool`). `error_code` is the router error `code` (the
  kind, the provider's code for `provider_error`, `"cancelled"` for cancelled), NULL on
  success. `models.refreshed_at` / `entries.refreshed_at` are the unix ms of the last
  successful describe/refresh that wrote the row (the `plugins.described_at` value at that
  write); operator price edits leave them unchanged.
- **`not_found` includes a tool row (N-5).** Unknown admin tool rows (`admin_tools_set_price`
  / `reset_price`) are 404 `not_found`; an unknown MCP tool *name* stays JSON-RPC `-32602`
  (D105's sentence meant the name, not a catalog row).
- **`timeout.details.deadline` (N-7).** The permitted values are the ten attempt deadlines
  listed in D105; `describe_ms`/`install_ms` are not `timeout` deadlines (they surface as
  `install_failed` stage `describe` on install, `status = error` on refresh).
- **`request_attempts.entry` comment (N-6)** covers `kind = tool|media`.
- **Admin orderings (N-11).** `admin_plugins_list`: `plugin_key` ascending;
  `admin_settings_list`: `plugin_key`, then `name`; `admin_aliases_list`: `alias`;
  `admin_models_list`: `name`, ties `plugin_key, surface, declared_name`;
  `admin_records_get` `attempts`: `attempt_index` ascending.
- **Telemetry drop counter reader (N-16).** The WARN line is
  `telemetry drop: queue full dropped=<n>` where `n` is the running total dropped since
  start; `p6_telemetry_drop` asserts the line on stderr and that the request still
  answers.
- **`p6_boot_default_plugin` seam (N-17).** `atomic_router::boot_default_plugins(ids,
  fetch: &dyn Fn(&str) -> Result<Vec<u8>, String>, …)` in `crates/atomic-router/src/lib.rs`
  takes the fetcher; the unit test passes a fake closure.

**Why.** Review #4 M-3, M-4, N-5, N-6, N-7, N-11, N-12, N-13, N-16, N-17: the refresh
response, the install budget and ten shape details were ambiguous.

**Cost.** No new admin op or field; one log line format.

---

## D110 — Documentation consistency after D106

*2026-12-23*

**Decision.** Mechanical fixes, no rule change: document headers name the full log
(`D1–D110`; `data-shapes.md` D79–D110); the canonical path is
`shared::settings::SettingsSource` (D102's heading abbreviates it); the `mcp-skills`
diagram reads bundled skills from the binary and plugin skills from the `skills` table
(D104); D96 gains the missing rows (D82→D101, D88/D103 session wording→D100 and D108,
D95→D105, D105 `not_found` wording→D109) and D105's preamble names D95.

**Why.** Review #4 N-2, N-4, N-9, N-10: stale header bounds, one path spelled two ways and
one diagram attributing bundled skills to `catalog`.

**Cost.** None.

---

## D111 — Final provider WIT: `provider-world`, escapes, async `invoke`, `invocation.inbound`

*2026-12-23*

**Decision.** `spec/provider-contract.md` carries `wit/provider.wit` verbatim. The final
WIT differs from the D57/D85/D100 sketch in five places (amends those clauses; the text of
old entries is unchanged):

- the package stays `atomic-router:provider@0.1.0`, the interface stays `provider`, and
  the **world is `provider-world`** (a world and an interface of one name collide in one
  package);
- WIT keywords are escaped: setting-kind `%string`, `%bool`, call-result `%stream`;
- **`invoke` is `async func`** (with `wit-bindgen` 0.64 only a WIT-async export gets a task
  context for `spawn_local`); `describe` and `install` remain synchronous;
- `invocation` carries **`inbound: option<stream<list<u8>>>`** (the host-created
  client→module stream, realtime only) and `session-handle` carries **`outbound` only**
  (`wasmtime` 52 lifts guest-returned streams as host-readable only, so a host-written
  `session-handle.inbound` could never work);
- the world's WASI 0.3.0 includes need the three WIT packages on disk as
  `wit/deps/{clocks,random,filesystem}.wit` (copied from `wasmtime-wasi` 52's p3 WIT;
  `crates/test-plugin/Cargo.toml` points at them).

**Why.** P1/P2 implementation deviations: keyword escapes and world rename are WIT
compiler requirements, async `invoke` is a `wit-bindgen` 0.64 requirement, and the inbound
stream direction follows wasmtime 52's stream lifting.

**Cost.** Contract text only; no version bump (0.1.0 is still the only version).

---

## D112 — Guest build command: plain cargo `wasm32-wasip2`, not `cargo component build`

*2026-12-23*

**Decision.** Provider modules build with
`cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin` (fixture: add
`--features incompatible`), producing
`target/wasm32-wasip2/release/atomic_router_test_plugin.wasm` via rustc's bundled
`wasm-component-ld`. `cargo-component` 0.21.1 stays pinned in the stack table but is not
used: it cannot decode `wit-bindgen` 0.64.1's encoded world (`invalid leading byte 0x43`).
This replaces the `cargo component build` step in D75/D106/D109 and is the command in
`AGENTS.md`, `spec/implementation-plan.md`, `docs/architecture.md` and `spec/L4-tech.md`
(research note `docs/research/2026-12-23-guest-toolchain.md`; the 2026-12-21 note stays
untouched).

**Why.** Every agent following `AGENTS.md` ran a command that failed; plain cargo emits
the same component path with the already-pinned toolchain.

**Cost.** One fewer wrapper; the tooling row names both the pin and the command.

---

## D113 — Skill URIs and result shapes follow rmcp 3.17 (`…/SKILL.md`, `Skill`)

*2026-12-23*

**Decision.** A skill's URI is its `SKILL.md` URI
`skill://<owner>/<skill>/SKILL.md`; other files are resources at
`skill://<owner>/<skill>/<path>` (percent-encoded). `skills/list` → `{"skills":[Skill]}` and
`skills/get` takes `{"uri":"skill://<owner>/<skill>/SKILL.md"}` (percent-encoding tolerant)
→ `{"skill":Skill}` where `Skill = {uri, frontmatter{name, description, …}, resources:
[{uri, digest, size}]}` (rmcp 3.17's model; `digest` = `sha256:` + 64 hex chars). A
non-`SKILL.md` or unknown URI on `skills/get` is JSON-RPC `-32602` `unknown skill`;
`resources/read` reads any file; `resources/list` lists one `SKILL.md` resource per skill.
rmcp validates the manifest (SKILL.md URI, frontmatter name = skill segment, SKILL.md in
the file list); invalid plugin skills are skipped with a WARN. Supersedes D104's skill-URI
rule (root URI `skill://<owner>/<skill>` and `skills/get` on it) and the D41/D65 list/get
sketches; amends D104 where it meets these shapes.

**Why.** rmcp 3.17 validates `skills/list`/`skills/get`; the documented root URI returned
`-32602 unknown skill` from `skills/get`.

**Cost.** None — same fields on the wire, corrected URIs and shapes.

---

## D114 — Error `details` live on `RouterError`; data-plane envelopes carry no `details`

*2026-12-23*

**Decision.** `RouterError.details` keeps every documented shape (D81, D105, D109), but it
is serialized only in the **admin REST** envelope and the **MCP** tool-error JSON text. The
data-plane envelopes (OpenAI, Anthropic, Decisions) have no `details` field: a data-plane
client sees `code`/`type` and `message` (the message names the deadline, setting or limit
where relevant), and the request record carries `error_code` / `error_message`. No
data-plane shape is added. Amends D81/D105 wording where it implied details on the data
plane.

**Why.** P2/P5 implementation deviation: the mandated OpenAI/Anthropic/Decisions envelopes
cannot carry `details` (e.g. `overloaded` sets `details.limit` on `RouterError` but the
OpenAI envelope drops it).

**Cost.** Data-plane clients get message text only; records and admin/MCP keep details.

---

## D115 — Admin REST request validation: `application/json` (415) and `body_limit_bytes` (413)

*2026-12-23*

**Decision.** Admin REST POST/PUT require `Content-Type: application/json` (media type
before `;`, case-insensitive; missing or wrong → 415 `unsupported_media_type`) and read the
body capped at the configured `limits.body_limit_bytes` (over → 413 `payload_too_large`,
not a hard-coded 1 MiB 400). `Control` carries `body_limit_bytes`, passed from the
composition root; `control::router::extract_args` performs both checks. Everything else in
admin REST (bearer auth, 404/405, argument extraction, 19 ops) is unchanged. Completes the
D69 posture ("POST/PUT require `application/json`") on the admin listener; test
`p4_admin_rest_validation`.

**Why.** The admin listener was the only POST/PUT surface skipping the documented
content-type check and using the wrong body cap.

**Cost.** Two `Control` arguments/checks; no new admin op or shape.

---

## D116 — Implementation plan and status docs match the shipped tree

*2026-12-23*

**Decision.** Housekeeping after P0–P6 (no behaviour change beyond D115):

- **Manifest** (`spec/implementation-plan.md`): add `wit/deps/{clocks,random,
  filesystem}.wit`; `crates/shared` is seven files (not "eight"); the uncompiled P2
  `crates/ingress/src/chat.rs` is deleted from the tree (dead code, never declared with
  `pub mod chat`) instead of listed.
- **Phase allowlists**: the phase table names the real deviations (P2 `wit/provider.wit`,
  `test-plugin`, fixture rebuild, root lint; P3 `catalog/src/lib.rs`; P5 `test-plugin`
  relay fix; P6 `p4_mcp_admin.rs` counts and `Control::install_bytes`), with a short
  "recorded deviations" list for the rest; the standing wiring allowance is unchanged.
- **Conformance kit**: the settings snapshot is read verbatim by `provider_host`, so the
  kit inserts every optional setting's non-null declared default text explicitly and
  overrides every `url` setting (optional included); the error snapshot is the same minus
  the required settings.
- **Status**: `README.md`, `docs/architecture.md` (§12 risk row, §15) and
  `spec/implementation-plan.md` state the implemented P0–P6 state and the commands that
  run; §14/L4 name the D112 toolchain; `p6_conformance_against_test_plugin` is recorded as
  living in `crates/conformance/tests/run_test_plugin.rs`.

**Why.** EGM drift report 1 (Low findings 8–10, Medium 6–7): the plan's "exact" manifest,
allowlists and kit wording disagreed with the shipped tree; status docs still said no code
existed.

**Cost.** Documentation only; one dead source file removed.

---

## D117 — AI/ML API provider module (`crates/provider-aimlapi`, Phase C1)

*2026-12-23*

**Decision.** Add a real guest wasm provider module, package
`atomic-router-provider-aimlapi` (workspace member 17, `cdylib`, `wasm32-wasip2`, plain
cargo like D112; built wasm `target/wasm32-wasip2/release/atomic_router_provider_aimlapi.wasm`).
It targets AI/ML API's OpenAI-compatible API at `https://api.aimlapi.com/v1`:

- **Settings**: `api_key` (secret, required, no default); `base_url` (url, default
  `https://api.aimlapi.com/v1`). **Hosts**: `["api.aimlapi.com"]`. Descriptor models:
  chat `deepseek/deepseek-v4.1-flash` (`streaming`, `tools`, `reasoning`),
  `deepseek/deepseek-chat` (`streaming`, `tools`),
  `aimlapi/deepseek-v4.1-flash-1214-uncensored` (`streaming`, `tools`, `reasoning`),
  `openai/gpt-4o-mini` (`streaming`, `tools`, `vision`), and embedding
  `openai/text-embedding-3-small`. Prices are plugin-owned lean defaults per 1M tokens
  (`input`/`cached`/`output`: 0.15/0.015/0.60 for flash, 0.27/0.07/1.10 for
  `deepseek-chat`, 0.15/0.075/0.60 for `gpt-4o-mini`, 0.02 input for the embedding);
  they are plausible list-price placeholders, not verified against aimlapi billing — the
  operator overrides them with `admin_models_set_price`. The WIT `model` record has no
  context-window/max-output fields, so those are not declared (1M ctx for the flash
  variants, 128k/8k for `deepseek-chat`, 128k/16k for `gpt-4o-mini` as operational
  knowledge).
- **`describe()`** needs no settings/network and returns the descriptor (no `/v1/models`
  call). **`install()`** validates present settings only: absent `api_key` is tolerated
  (D87 — logs a warning and succeeds), a present empty/whitespace `api_key` or a
  non-http(s) `base_url` is `provider_error{400, invalid_setting}`.
- **`invoke()`** on `chat`: requires `api_key` (else `provider_error{400, missing_setting,
  "api_key"}`), maps `chat.request/v1` to `POST {base_url}/chat/completions`
  (`Authorization: Bearer`, normalized messages → OpenAI messages incl. tool_calls /
  tool results / image data-URI parts, `tools` → function tools, named `tool_choice` →
  `{type:function, function:{name}}`, sampling fields verbatim, `stream_options.
  include_usage` when streaming; `extensions` keys are forwarded top-level and omitted on
  collision). Streaming parses upstream SSE (and a plain JSON body fallback) into
  `chat.event/v1`: `text_delta`, `reasoning_delta` (from `reasoning_content`/`reasoning`),
  assembled `tool_call_start`/`tool_call_delta`, one `usage` event before `finish`
  (`input_tokens = prompt_tokens − cached`, `cached_input_tokens` from
  `prompt_tokens_details.cached_tokens` / `cached_tokens` / `prompt_cache_hit_tokens`),
  and a final `finish` with the mapped reason or `reason=error` + error object for
  in-stream errors. Non-streaming maps the OpenAI completion JSON to
  `chat.response/v1` (text/tool_call blocks, finish_reason, usage). Non-2xx upstreams map
  to `provider_error{status, code, message}` preserving the upstream error code/message
  where present. No retries; malformed bodies never panic.
- **`invoke()`** on `embedding`: maps `embedding.request/v1` to
  `POST {base_url}/embeddings` and returns `embedding.response/v1` with usage normalized
  (`input_tokens` = prompt tokens, `output_tokens` 0, `cached_input_tokens` 0); other
  surfaces return `provider_error{400, unsupported_surface}`.
- Workspace wiring: root `Cargo.toml` member; `workspace_deps` allowlist gains the crate
  (17 members); `AGENTS.md`, `README.md` and `spec/implementation-plan.md` verification
  commands/manifest list the new guest crate.

**Why.** Phase C1 needs a real provider module to exercise atomic-router end to end (chat
streaming, tool calls, settings, models) without a test double.

**Cost.** The descriptor carries no plugin-name field (`aimlapi` is the package/wasm
stem, not a descriptor value) and no context-window/max-output metadata; `hosts` is fixed
to `api.aimlapi.com`, so a `base_url` override on another host (e.g. a local stub) is
rejected by the host allowlist unless the descriptor is extended.


---

## D118 — Model reasoning controls travel in `extensions` (`reasoning_effort` passthrough)

*2026-12-23*

**Decision.** The normalized chat payload (`atomic-router.chat.request/v1`) covers
cross-format fields only; model-specific reasoning controls are pass-through `extensions`
(D60, D88, D103). `translation` no longer lists `reasoning_effort` (OpenAI Chat),
`reasoning` (OpenAI Responses) or `thinking` (Anthropic Messages) in its known-top-level
tables (`crates/translation/src/extensions.rs`): each is captured verbatim in the
normalized request's `extensions` object, re-emitted on the response of the same route
(D103), and a provider module that understands it forwards the key top-level to its
upstream unchanged — `provider-aimlapi` forwards every extension key top-level, mapped
fields win on collision. No normalized reasoning field is added. Tests:
`translation::chat::tests::model_reasoning_controls_land_in_extensions` (all three
formats), `provider-aimlapi` `tests::forwards_reasoning_effort_extension_top_level`;
`spec/provider-contract.md` states the rule.

**Why.** Phase C2 F1: `reasoning_effort` was listed as a known OpenAI Chat top-level field,
so translation dropped it while no normalized field carried it and provider-aimlapi never
forwarded it (direct upstream `reasoning_effort:"none"` stopped reasoning; through the
router it did not). The same silent drop applied to Responses `reasoning` and Anthropic
`thinking` — also known top-level, also not in the normalized schema.

**Alternatives.** Add a normalized `reasoning_effort` field to `chat.request/v1` and map it
per wire format/provider — rejected: the three formats' reasoning controls have different
shapes (a string enum vs `{effort}` vs `{type, budget_tokens}`), so one normalized field
would be Chat-shaped and every module would have to translate it; the contract calls the
normalized schema cross-format. Special-case only `reasoning_effort` in provider-aimlapi —
rejected: `translation` already drops it before the module, and every module would repeat
the special case.

**Cost.** A client's reasoning knob is forwarded verbatim in its own wire-format shape (a
module whose upstream has no equivalent ignores it), and is re-emitted on the response
top-level like any extension.

---

## D119 — aimlapi descriptor: add `deepseek/deepseek-v4.1-flash-1214`; descriptor models are static

*2026-12-23*

**Decision.**

- `crates/provider-aimlapi` declares `deepseek/deepseek-v4.1-flash-1214` (surface chat,
  capabilities `streaming`, `tools`, `reasoning`; prices the same as the flash-1214 family:
  0.15 / 0.015 / 0.60 per 1M input / cached / output; 1 048 576-token context and 393 216
  max output as operational metadata — the WIT `model` record has no context fields). The
  descriptor now has 6 models (5 chat + 1 embedding); the embedding stays
  `openai/text-embedding-3-small` (aimlapi `/v1/models` type `openai/embeddings`, 8 000
  context).
- **Descriptor models are static** (recorded in `spec/provider-contract.md`): a module
  declares them in `describe()`; v1 never calls the provider's `/v1/models` and does not
  consult an account allowlist at ingestion. A key's allowlist may be narrower — a declared
  model the key cannot use stays listed in `/v1/models` and surfaces as the upstream error
  on the request and its record; operator aliases rename canonical names, never hide a
  declared model.

**Why.** Phase C2 F2/F3: the supplied key rejected `deepseek/deepseek-v4.1-flash` (403
`model_not_allowed`) but allows `deepseek/deepseek-v4.1-flash-1214` (direct 200), which the
descriptor omitted. The key's `GET /v1/key` `allowed_models` is exactly
`deepseek/deepseek-v4.1-flash-1214` and `aimlapi/deepseek-v4.1-flash-1214-uncensored`; it
has `model:embeddings` scope but **no embedding model is allowed** — every one of the 15
aimlapi `openai/embeddings` models returns 403 `model_not_allowed` (14 probed directly in
C3, `openai/text-embedding-3-small` already 403 in C2 and again through the router), so no
embedding model "the key allows" exists to declare. The other declared chat models
(`deepseek/deepseek-v4.1-flash`, `deepseek/deepseek-chat`, `openai/gpt-4o-mini`) are not
allowed by this key either; the module is key-agnostic and keeps them declared.

**Cost.** One more catalog row; with this key 2 of the 6 declared models are usable and a
successful (200) embedding through aimlapi stays unverifiable (route, error envelope and
record are verified; a 200 embedding through the router is covered with the test plugin).

---

## D120 — Spec clarifications: MCP 2026-07-28 headers/`_meta`; `/v1/models` shape trigger

*2026-12-23*

**Decision.** Docs only; code already did this and the spec now says it exactly:

- `spec/data-shapes.md` §7 records the 2026-07-28 Streamable-HTTP request signals that
  `rmcp` 3.17 enforces: `MCP-Protocol-Version: 2026-07-28` requests carry `Mcp-Method`
  (= the JSON-RPC `method`; `initialize` may omit it but a supplied one must match),
  `Mcp-Name` (= `params.name` for `tools/call`, `params.uri` for `resources/read`; rmcp
  also for `prompts/get`, `resources/subscribe`/`unsubscribe`), `Mcp-Param-*` only for
  `x-mcp-header`-annotated tool arguments (none of ours), and `params._meta` with
  `io.modelcontextprotocol/protocolVersion` (equal to the header) and
  `io.modelcontextprotocol/clientCapabilities`; missing/mismatched headers → HTTP 400
  JSON-RPC `-32020`, missing/malformed `_meta` → HTTP 400 `-32602`; `initialize` is the
  legacy handshake and needs neither; `stateless_protocol_metadata_required` stays false
  and the router adds no validation of its own.
- The `/v1/models` Anthropic-shape trigger is stated exactly as
  `crates/ingress/src/models.rs` implements it, everywhere it is described (data-shapes
  §5, L0, L3 catalog-discovery, L4, `docs/architecture.md`): Anthropic shape iff the
  request carries the `anthropic-version` or `x-api-key` header — presence only, any value
  (empty included), header names case-insensitive; otherwise OpenAI shape.
- C2's other ambiguity notes were already true and are unchanged: a secret setting's
  `Setting.value` is `"••••"` when set; `search_tool` is empty with a descriptor that
  declares no entries; Claude Code's empty `result` field is a client quirk.

**Why.** Phase C2 ambiguities; docs must match code (AGENTS.md rule 3).

**Cost.** Documentation only.

---

## D121 — aimlapi provider: every surface + eight opaque tool/media entries

*2026-12-23*

**Decision.** `crates/provider-aimlapi` grows from chat + embeddings to the full aimlapi
API surface (Phase D2), staying static and contract-exact. New files:
`src/decision.rs`, `src/audio.rs`, `src/realtime.rs`, `src/opaque.rs` (plus shared helpers
in `src/lib.rs`).

- **Models (12 declared; prices are aimlapi catalogue list prices from
  `/v1/models?include=pricing`, D119 static).** Chat 5 with corrected prices:
  `deepseek/deepseek-v4.1-flash` 0.0675 / 0.00135 / 0.27 per 1M input / cached / output;
  `deepseek/deepseek-chat` 0.15 / 0.003 / 0.6; `deepseek/deepseek-v4.1-flash-1214`
  0.0675 / 0.00135 / 0.27; `aimlapi/deepseek-v4.1-flash-1214-uncensored` 0.1 / 0.01 / 1.0;
  `openai/gpt-4o-mini` 0.15 / 0.075 / 0.6. Embedding unchanged
  (`openai/text-embedding-3-small`, 0.02 per 1M input tokens). Decision `liquid/d1.2`
  (`requests` 0.000001 per call — approximates $0.02/M input tokens at ~50 tokens per
  question; no token rule, so the required `measures.requests = 1` is single-counted)
  and free alt `scaledown/classify` (`requests` 0). Audio TTS `alibaba/qwen3-tts-flash`
  (`seconds` 0.00006 — ~6 text tokens/s at $0.01/1000) and `openai/tts-1` (`seconds`
  0.00009 — same conversion at $0.015/1000). Audio STT `deepgram/whisper-tiny`
  (`seconds` 0.000055). Realtime `openai/gpt-realtime-2.1-mini` (`seconds` 0.001 ≈
  $0.06/min, blended approximation of the text/audio token prices). TTS and realtime
  per-second prices are approximations of token-billed list prices; operator prices
  override them.
- **Settings / hosts.** Add optional `tools_base_url` (url, default
  `https://tools.aimlapi.com`; validated at install like `base_url`). Host allowlist is
  `api.aimlapi.com` + `tools.aimlapi.com` (WS uses the same allowlist); the realtime WS
  URL derives `wss://` from `base_url` + `/realtime?model=<percent-encoded id>`.
- **Decision** (`decision.rs`): normalized `decision.request/v1` `state` + `questions`
  array → `POST {base_url}/decisions` body `{model, state?, questions: {<id>: {type:
  "choice", instructions: prompt, criteria: {<option value>: <description ?? null>}}}}`;
  choice-only (a `type` other than `choice`, no options, no id/prompt → 400
  `invalid_request`). Response `answers` map → array `{question_id, type: "choice",
  choice, confidence, probabilities}`; usage is the normalized upstream tokens plus
  `measures.requests = 1`; non-choice answer → 502 `upstream_error`.
- **Audio TTS** (`audio.rs`): `POST {base_url}/audio/speech` OpenAI speech body
  `{model, input, voice, response_format: format, speed}` (defaults `alloy` / `mp3` /
  1.0) + forwarded extensions; raw bytes → `audio_tts.response/v1` `{audio_base64, mime,
  usage}`; `mime` from an `audio/*` Content-Type else from the requested format;
  `measures.seconds` derived by the duration rule below.
- **Audio STT** (`audio.rs`): `POST {base_url}/stt/create` JSON `{model, url:
  "data:<mime>;base64,…", language?, prompt?}` (+ extensions) → `generation_id` → poll
  `GET {base_url}/stt/{id}` (500 ms, ×1.5, 2 s cap, 240 s budget) until
  `completed`/`error`; transcript = `result.text` else Deepgram
  `results.channels[0].alternatives[0].transcript` else a string result; seconds =
  Deepgram `metadata.duration` (top-level or under `results`) if present, else derived
  from the input audio; async error → 502 `generation_error`, budget → 504 `timeout`.
- **Duration rule (`audio_seconds`).** WAV: RIFF `fmt ` byte rate + `data` chunk size →
  exact; else MPEG Layer III frame scan (ID3v2 skip, 1152/576 samples per frame,
  144/72·bitrate/sample-rate length) → exact; else nominal-bitrate estimate from byte
  length (mp3/aac 16 kB/s = 128 kbps, ogg/opus 6 kB/s, flac 125 kB/s, wav/pcm 48 kB/s,
  default 16 kB/s), rounded to 1 µs. STT prefers `metadata.duration`; TTS always
  derives from the returned audio (aimlapi returns credits/USD only).
- **Realtime** (`realtime.rs`): `invoke` with `surface = realtime` and payload
  `realtime.session/v1` opens a WS to the derived URL with `authorization: Bearer <key>`
  and relays OpenAI Realtime JSON events verbatim both ways (inbound → `ws.send`,
  `ws.recv` → outbound stream), same pattern as `test-plugin`; no usage block; connect
  failure → 502 `upstream_error`. OpenAI Realtime family only (one declared model).
- **Eight opaque entries** (`opaque.rs`; request `opaque.request/v1` `{arguments}`,
  response `opaque.response/v1` with JSON text content — the whole upstream response —
  plus `image` blocks for `b64_json` / OCR `image_base64`, `measures.calls = 1`,
  `measures.usd` from `meta.usage.usd_spent` or `cost.actual_usd`):
  - `media`: `image_generate` (POST `/v1/images/generations`, default model `flux/schnell`);
    `image_edit` (POST `/v1/images/edits`, default `x-ai/grok-imagine-image`, `image`
    string or non-empty array of URLs); `video_generate` (POST
    `/v2/video/generations`, default `minimax/h3-lite`, poll `GET ?id=`); `video_get`
    (GET `/v2/video/generations?id=`); `audio_generate` (POST `/v2/generate/audio`,
    default `stable-audio`, poll `GET ?id=`); `ocr` (POST `/v1/ocr`, default
    `mistral/mistral-ocr-2512`; a string `document` maps to `{type: "document_url",
    document_url}`).
  - `tool`: `tools_search` (query → POST `/v1/tools/search` `{query, limit?}`; no query →
    GET `/v1/tools[?provider=]`), `tools_run` (POST `/v1/tools/run`; 200 is terminal, 202
    polls `GET /v1/tools/runs/{id}` respecting `Retry-After` 1–5 s until
    completed/failed/stopped/timed_out).
  - `base_url` is the `/v1` base; `/v2/...` endpoints (video, audio generation) use the
    API root (`base_url` with a trailing `/v1` stripped).
  - Entry prices: `calls` 0 + `usd` 1 per 1 (cost = reported USD, finite `sort_price`).
    All inputs are JSON objects with `additionalProperties: true` where model-specific
    fields pass through. Responses take upstream errors verbatim (non-2xx preserved;
    2xx `error` → 502); job `status:"error"` → 502 `generation_error` from
    `error.message`; tool run `failed`/`timed_out`/`stopped`/`is_error` → `is_error:true`
    content (not a transport error); poll budgets are 240 s for media and 55 s for tool
    runs (inside the host `media_ms` 300 s / `tool_run_ms` 60 s defaults), timeout → 504
    `timeout` with the job id in the message.
- **Extensions.** Decision, `audio_tts`, `audio_stt` (like chat and embedding) forward
  `extensions` keys top-level to the upstream body unless the mapped field exists.

**Why.** Phase D1 recon (plan at `~/.freehand/atomic-router-work/phaseD-1/plan.md`)
showed the full-access aimlapi key (`allowed_models: null`) can exercise every aimlapi
model and tool API; the 8 entries are the lean set covering images, video, audio music,
OCR and Agent Tools without webhook/preprocess flows, and `video_get` resumes a
`video_generate` that hit the poll budget. Excluded: the `openai/gpt-6-luna` decision
array wire, other realtime protocol families (GPT-Live, Gemini Live, Qwen TTS), token-
billed video models, audio preprocess/cover flows, Anthropic batches.

**Cost.** Four new provider source files; tests 9 → 38 in the crate; wasm 689 942 B in the
Phase D2 report (`~/.freehand/atomic-router-work/phaseD-2/report.md`).

---

## D122 — aimlapi provider: free `video_get` read, `tools_search` limit 40, observed media default prices

*2026-12-23*

**Decision.** Phase D3 full-access matrix findings F3–F5 fixed in `crates/provider-aimlapi`:

- **`video_get` is a free read (amends D121).** `GET /v2/video/generations?id=…` echoes
  the generation's `meta.usage.usd_spent`; the entry now reports `measures.calls = 1` only
  (`outcome.usd = None`) so the router does not charge the generation again on a read.
  `video_generate` (and `audio_generate`, `image_generate`, `image_edit`, `ocr`) still
  charge once from `measures.usd` = upstream-reported `usd_spent`; `tools_search` reports
  no `usd`; `tools_run` reports `cost.actual_usd` once at the terminal run view. Every
  other read-style entry was checked: none echoes another operation's cost.
- **`tools_search` `limit` maximum 40 (was 50)** in the descriptor `input_schema`, matching
  upstream `tools.aimlapi.com` (limit 41 or 50 → 400 `invalid_input` "limit: Number must
  be less than or equal to 40"; limit 40 → 200). The router still passes tool arguments
  through unvalidated (D66, mcp-tool-call flow); the upstream 400 maps through
  `upstream_http_error` to provider status 400, code `invalid_input`, message unchanged.
  Other entry schemas checked against the upstream docs-json/plan limits and already
  match: `video_generate.duration` 4..15, `audio_generate` `seconds_start`/`seconds_total`
  1..47 and `steps` 1..1000, `image_generate.num_images` 1..4, `image_edit.n` 1..10,
  `tools_search.query` maxLength 500, `tools_run.wait_ms` 0..120000, `max_cost_usd` ≥ 0.
  `image_edit.image` stays the generic 1..16 array (the grok docs-json says up to 5; a
  model-specific upstream cap, not clamped).
- **Observed media default prices** (descriptor entry/`model` descriptions now state
  both; no numeric change to entry pricing — entries stay priced `calls` 0 + `usd` 1, i.e.
  cost = upstream-reported `usd_spent`, and opaque entries declare no model prices):
  `flux/schnell` catalogue list `$0.003` per megapixel, observed billing **flat $0.003 per
  image** (256×256, credits 6000); `stable-audio` catalogue list `$0.00125/s`, observed
  billing **$0.0175 for a 1 s clip** (credits 35000, ≈14 s minimum). All 12 declared
  standardized model prices were re-checked against `/v1/models?include=pricing`
  (`phaseD-1/models-priced.json`): they agree (the list entry for `openai/gpt-4o-mini`
  carries only the 0.6/M output unit while the descriptor declares the OpenAI list input
  0.15 / cached 0.075 / output 0.6; TTS, realtime and decision keep their D121 documented
  per-second/per-request approximations).

**Why.** Phase D3 F3 (router-recorded $0.1868 vs actual key spend $0.1168 — the whole gap
was `video_get` re-reporting $0.07), F4 (live tool-loop attempt failed with 400 because
the model followed the descriptor's 50), F5 (plan estimates used per-MP / list rates the
upstream does not bill at 1 s).

**Cost.** One `read_outcome` path in `opaque.rs`; descriptor strings and one schema
maximum; tests 38 → 41 in the crate.

---

## D123 — WS upgrade refusals surface the upstream status text and bounded body

*2026-12-23*

**Decision.** Phase D3 finding F2 fixed across host, module and spec:

- **Host `ws-connect` error string** (`crates/provider-host/src/host_api.rs`): on an HTTP
  upgrade refusal the error is `HTTP error: <status> <reason>: <body>` — the status line
  text (e.g. `403 Forbidden`) plus the response body, UTF-8-lossy, control characters
  replaced by spaces, trimmed, capped at **2048 bytes** (a trailing `…` marks truncation);
  an empty body omits `: <body>`. Non-HTTP connect failures keep the transport error's
  display text. This is the `ws-connect: result<_, string>` channel; `http-fetch` already
  returns status, headers and body separately.
- **provider-aimlapi realtime mapping** (`crates/provider-aimlapi/src/realtime.rs`): parse
  the refusal; when the body is a JSON object with a non-null `error`, the `provider-error`
  keeps the **upstream status, code and message** (same mapping as a non-2xx HTTP response
  — e.g. 403 `realtime_not_eligible` + its text); otherwise status is the upstream status,
  code `upstream_error`, message is the full host string (status text + bounded body);
  non-HTTP connect failures stay 502 `upstream_error` with the host string. The ingress
  OpenAI Realtime `error` event carries that code/message and the attempt row records the
  same `http_status` / `error_code` / `error_message` (the session's request row stays
  http 101).
- **Spec stated**: `spec/provider-contract.md` (host-calls bullet: `ws-connect` refusal
  string format/bounds), `spec/data-shapes.md` §4 (realtime pre-commit WS refusal mapping),
  `spec/L3-flows/realtime-session.md` (note).

**Why.** Phase D3 F1/F2: the upstream 403 refusal body
`{"error":{"code":"realtime_not_eligible","message":"Realtime sessions are available to
accounts with at least $10 of completed payments…"}}` was dropped; the event and record
said only `HTTP error: 403 Forbidden`. The rule was unstated in the spec.

**Cost.** An upgrade refusal body up to 2 KB rides the error string; wrapped in an
unparseable refusal the message carries that string verbatim.

---

---

## D124 — Realtime relay: one long-lived session event loop; `ws-handle.recv` is `async func`

*2026-12-23*

**Decision.** Two realtime relay defects found by the Phase D7 through-router pass are fixed:

- **Provider host (`crates/provider-host/src/realtime.rs`).** A realtime session's wasm store
  is driven by one dedicated tokio task running a single `Store::run_concurrent` for the whole
  session: its closure future waits on a shutdown oneshot, poked by `send_event` through a
  channel. The ingress handler talks to the session through unbounded channels (`send_event`;
  `next_event` is a `tokio::time::timeout` on the outbound channel, returning `Pending` on the
  poll window); a driver `run_concurrent` error is kept and returned as `HostError::Trap` when
  the outbound stream closes. The per-dispatch CPU budget is armed once with a shared epoch
  counter, replenished on each emitted event and on each `send_event`. The session no longer
  calls/re-enters `run_concurrent` per `next_event` poll or drops that future on the poll
  window — wasmtime 52 traps (`wasm trap: cannot enter component instance`) when a
  `run_concurrent` future is dropped/re-entered mid-session.
- **Contract and host API (`wit/provider.wit`, `crates/provider-host/src/host_api.rs`).**
  `ws-handle.recv` becomes `async func()`; the host implements the generated
  `HostWsHandleWithStore` trait and polls the stream inside `Accessor::with` per poll. With
  `imports: { default: async }`, a sync WIT `recv` whose host implementation returns a Future
  is awaited synchronously inside the guest fiber (wasmtime `block_on`), blocking the whole
  store event loop until the socket yields, so the guest's inbound task and the inbound stream
  producer never ran. `send` and `close` stay sync. The contract string stays
  `atomic-router:provider@0.1.0` (pre-release WIT amendment, as D111/D123);
  `provider-aimlapi` and `test-plugin` await `handle.recv()` and their wasm is rebuilt.

**Why.** Phase D7 (the upstream realtime gate opened): the first through-router turn trapped
the store on the second server event (`cannot enter component instance`, record
`01a2a464-4449-77bd-8fd0-ea3271c0a757`) and, once driven without the trap, the client→server
relay delivered no event at all (`p5_realtime_client_event_relay` timed out on HEAD too; the
P5 report already noted the inbound path was integration-untested).

**Spec stated.** `spec/provider-contract.md` (WIT block + host-calls bullet),
`spec/L3-flows/realtime-session.md` (notes), `spec/implementation-plan.md` (P5 test list adds
`p5_realtime_client_event_relay`), header decision ranges in architecture/vision/data-shapes/
implementation-plan to D124.

**Cost.** One wasm store + driver task per session (unchanged), one extra `poke` channel and
one `shutdown` oneshot; WIT ABI change for `ws-handle.recv` (all in-repo plugins rebuilt).


---

## D125 — OpenRouter provider module (`crates/provider-openrouter`)

*2026-12-24*

**Decision.** Add a second real guest wasm provider module, package
`atomic-router-provider-openrouter` (workspace member 18, `cdylib`, `wasm32-wasip2`, plain
cargo like D112; built wasm
`target/wasm32-wasip2/release/atomic_router_provider_openrouter.wasm`). It targets
OpenRouter's OpenAI-compatible API at `https://openrouter.ai/api/v1`.

- **Surfaces**: `chat` (non-streaming + SSE streaming, client tools + `tool_choice`,
  `extensions` forwarded top-level verbatim exactly as provider-aimlapi — e.g.
  `reasoning_effort` / `reasoning` reasoning controls, mapped fields win on collision,
  tool/image/tool-result message mapping, usage/cost, finish reasons, upstream error
  mapping) and `embedding` (`POST /embeddings`). Decision, audio, realtime and opaque
  entries are not declared; other surfaces return `provider_error{400,
  unsupported_surface}`. `describe()` is static (D119): no `/v1/models` call at
  describe, install or request time.
- **Models — 16 static**: 4 cheapest paid chat, 8 strong popular chat across vendors, 2
  free `:free` chat, 2 cheap embeddings. Prices and context lengths are a live snapshot
  of `GET https://openrouter.ai/api/v1/models` (489 models) and `GET
  https://openrouter.ai/api/v1/embeddings/models` (43 models) taken 2026-12-24, converted
  from per-token USD to per-1M-token rules (`prompt` → `input_tokens`, `completion` →
  `output_tokens`, `input_cache_read` → `cached_input_tokens`). A model whose catalogue
  record has no `input_cache_read` ships no cached rule (the measure then costs 0 by the
  `data-shapes.md` §3 rule; listed `—` below). The WIT `model` record has no context
  field, so context lengths are recorded here (`context_length` from the live record;
  `top_provider.context_length` can be lower, e.g. `qwen/qwen4-35b-a3b` 500,000 vs
  1,048,576); upstream tiered long-context overrides are not represented in the flat
  descriptor (base rate below; `openai/gpt-5.5` doubles ≥272k prompt tokens and
  `x-ai/grok-4.7` doubles ≥200k). Live `usage.cost` can differ from descriptor-rate
  multiplication (observed ~4.3× on `deepseek/deepseek-v4.1-flash-1214`) and is carried
  as `measures.usd`.

| declared_name | surface | capabilities | ctx | in / cached / out ($/1M) |
| --- | --- | --- | --- | --- |
| `deepseek/deepseek-v4.1-flash-1214` | chat | streaming, tools, vision, reasoning | 1,048,576 | 0.02 / 0.018 / 0.10 |
| `qwen/qwen4-35b-a3b` | chat | streaming, tools, vision, reasoning | 1,048,576 | 0.02 / — / 0.15 |
| `nvidia/nemotron-3.5-lightning` | chat | streaming, tools, reasoning | 262,144 | 0.025 / 0.005 / 0.10 |
| `mistralai/mistral-nemo` | chat | streaming, tools | 131,072 | 0.029 / — / 0.03 |
| `anthropic/claude-sonnet-4.6` | chat | streaming, tools, vision, reasoning | 1,000,000 | 3.0 / 0.30 / 15.0 |
| `openai/gpt-5.5` | chat | streaming, tools, vision, reasoning | 1,050,000 | 5.0 / 0.50 / 30.0 |
| `google/gemini-3.5-flash` | chat | streaming, tools, vision, reasoning, audio_in | 1,048,576 | 1.5 / 0.15 / 9.0 |
| `deepseek/deepseek-v3.2` | chat | streaming, tools, reasoning | 163,840 | 0.26 / 0.13 / 0.38 |
| `meta-llama/llama-4-maverick` | chat | streaming, tools, vision | 524,288 | 0.35 / 0.17 / 1.0 |
| `qwen/qwen3.8-max-0902` | chat | streaming, tools, vision, reasoning | 1,000,000 | 2.0 / 0.25 / 6.0 |
| `x-ai/grok-4.7` | chat | streaming, tools, vision, reasoning | 500,000 | 2.0 / 0.50 / 6.0 |
| `mistralai/mistral-large-4-0` | chat | streaming, tools, vision, reasoning | 1,048,576 | 0.70 / 0.07 / 2.10 |
| `z-ai/glm-5.3:free` | chat | streaming, tools, reasoning | 1,048,576 | 0 / — / 0 |
| `google/gemma-4-31b-it:free` | chat | streaming, tools, vision, reasoning | 262,144 | 0 / — / 0 |
| `perplexity/pplx-embed-v1-0.6b` | embedding | — | 32,000 | 0.004 (input only) |
| `openai/text-embedding-3-small` | embedding | — | 8,192 | 0.02 (input only) |

- **Settings**: `api_key` (secret, required, no default), `base_url` (url, default
  `https://openrouter.ai/api/v1`), plus optional `http_referer` (string) and `title`
  (string) — sent as `HTTP-Referer` and `X-Title` attribution headers when non-empty.
  **Hosts**: `["openrouter.ai"]`. `install()` validates present settings only: absent
  `api_key` is tolerated with a warning (D87), a present empty `api_key`, a non-http(s)
  `base_url`, or a control character in `http_referer`/`title` is `provider_error{400,
  invalid_setting}`.
- **Usage/cost**: `usage` normalizes as in provider-aimlapi (uncached `input_tokens`,
  `cached_input_tokens`, `output_tokens`; `prompt_tokens_details.cached_tokens`,
  `cached_tokens`, `prompt_cache_hit/miss_tokens`); OpenRouter's numeric `usage.cost`
  (also on the final streaming chunk via `stream_options.include_usage`) is carried as
  `measures.usd`. Chat/embedding price rules are token-based and carry no `usd` rule, so
  `request_attempts.cost_usd` / `requests.cost_usd` stay the descriptor-rate estimate
  (`data-shapes.md` §3) while the upstream-reported USD is preserved on the attempt
  `usage.measures.usd` (record-only; matching the D121/D122 entry pattern would need a
  `usd` price rule and a double-count-free `compute_cost`). Error mapping preserves an
  upstream `error.code` string or numeric code as a string plus the message, otherwise
  `upstream_error`; the provider-error `status` is the upstream HTTP status.
- **Tests/wiring**: 17 provider-crate unit tests (descriptor/data-shapes validity,
  settings validation, attribution headers, chat/embedding request translation,
  extensions passthrough, SSE text/reasoning/tools/usage/cost/finish, stream errors, plain
  JSON fallback, non-stream response, error mapping, embedding response). Workspace
  wiring: root `Cargo.toml` member; `workspace_deps` allowlist gains the crate (18
  members); `AGENTS.md`, `README.md` and `spec/implementation-plan.md` verification
  commands list the build, the `cargo test -p atomic-router-provider-openrouter --lib`
  unit-test line and the new exclusions.

**Why.** Second real provider module exercising the same contract against a
multi-vendor catalogue; needed for real chat/embeddings traffic through the router.

**Cost.** `hosts` is fixed to `openrouter.ai`, so a `base_url` override on another host
(e.g. a local stub) is rejected by the host allowlist unless the descriptor is extended
(as D117). Catalogue prices are a dated static snapshot and can drift; operators override
via `admin_models_set_price`. No entries/skills, no decision/audio/realtime.

---

## D126 — fal.ai provider module (`crates/provider-fal`)

*2026-12-24*

**Decision.** Add a third real guest wasm provider module, package
`atomic-router-provider-fal` (workspace member 19, `cdylib`, `wasm32-wasip2`, plain cargo
like D112; built wasm
`target/wasm32-wasip2/release/atomic_router_provider_fal.wasm`). It targets the fal.ai
Queue API at `https://queue.fal.run`.

- **Surfaces**: media entries only (kind `media`, invoked as `surface = media` through the
  existing opaque envelope). Eight entries: seven queue entries and one free read.
  Other surfaces return `provider_error{400, unsupported_surface}`. `describe()` is
  static (D119): no fal API call at describe, install or request time.
- **Entries, endpoints, schemas, prices** (all prices USD, static per-call estimates from
  `GET https://api.fal.ai/v1/models/pricing` and `POST
  https://api.fal.ai/v1/models/pricing/estimate`, snapshot 2026-12-24; input/output JSON
  Schemas extracted verbatim from the per-model OpenAPI
  `https://fal.ai/api/openapi/queue/openapi.json?endpoint_id=<id>` the same day, `$ref`s
  inlined, top-level `type: object` + `additionalProperties: true` added, `required`
  exact; embedded in `src/schemas.rs`):

| entry | fal endpoint | required | price rule `calls` (USD/call) | observed price / source |
| --- | --- | --- | --- | --- |
| `image_generate` | `fal-ai/flux/schnell` | `prompt` | 0.003 | estimate exact: `megapixels` qty 1 × $0.003 for `image_size: square` (1 MP billing minimum); list $0.003/megapixels |
| `image_edit` | `ideogram/v4.6/edit` | `prompt`, `image_url` | 0.06 | list $0.001/units; model page: per output image ≤2K very_low $0.008, low $0.03, medium $0.06 (default), high $0.22 |
| `video_generate` | `fal-ai/pixverse/v6/text-to-video` | `prompt` | 0.225 | estimate complete/exact: 5 s (default) × $0.045/s at 720p (default) without audio; list base $0.005/seconds (page: 360p $0.02/s, 540p $0.035/s, 720p $0.045/s, 1080p $0.09/s; with audio $0.025/$0.035/$0.045/$0.06/$0.09/$0.115) |
| `video_get` | (read by id) | `id` | 0.0 | free read (D122 pattern: `measures.calls = 1`, no `measures.usd`) |
| `audio_tts` | `heygen/heygen-voice/turbo` | `text` | 0.004 | list $0.004 per 1000 characters; nominal 1,000-character call |
| `audio_stt` | `fal-ai/cohere-transcribe` | `audio_url` | 0.004166667 | list $0.00006944444 per second; nominal 60-second clip (× 60) |
| `upscale` | `fal-ai/esrgan` | `image_url` | 0.000575 | list $0.000575 per compute second; nominal 1-second call |
| `background_remove` | `fal-ai/imageutils/rembg` | `image_url` | 0.000575 | list $0.000575 per compute second; nominal 1-second call |

  Each entry carries exactly one `calls` price rule at the static estimate, so `sort_price`
  equals the estimated call cost (`calls: 1 × rate / 1`). The module also reports
  `measures.usd` equal to the estimate; it has no `usd` rule and therefore costs 0 in the
  router's cost formula (no double count). Operators override with `admin_tools_set_price`.
  Output schemas are declared for the seven model endpoints (`null` for `video_get`, whose
  output is either the queue status or model output). Required string fields are also
  validated locally before submit → `provider_error{400, invalid_request}`. Other cheap
  candidates checked and not declared: `pixverse/v7/text-to-video` ($0.00444/units; page
  $0.03552/s at 480p, $0.07104/s at 720p — costlier than v6 at 720p), `bytedance/seedance-2.0/mini/text-to-video`
  ($0.007/1000 tokens), `fal-ai/index-tts-2/text-to-speech` ($0.002/s, requires `audio_url`
  + `prompt`), `fal-ai/wizper` ($0.001111/compute-second), `fal-ai/birefnet/v2` ($0.000575/compute-second).
- **Queue call pattern**: `POST {base_url}/{endpoint_id}` with `Authorization: Key <api_key>`,
  `Content-Type: application/json`, and `X-Fal-Request-Start-Timeout: <start_timeout_s>`
  (default 30 s; not the deprecated `X-Fal-Request-Timeout`). Submit accepts 200/202
  `QueueStatus`, requires `status`, `request_id`, `status_url` and `response_url`, and keeps
  `status_url`/`response_url` verbatim (fal returns owner/app-only URLs, not the full
  endpoint path; a poll's `COMPLETED` status may omit `response_url`, so the submitted URL
  is kept as the fallback). The status poll is `GET <status_url>`: HTTP 202 → pending; HTTP 200 with
  `status == "COMPLETED"` → done unless `error`/`error_type` is present (→ 502,
  `code = error_type` else `generation_error`, message from `error`); HTTP 200
  `IN_QUEUE`/`IN_PROGRESS` → pending; any other 200 status → 502 `upstream_error`; 404 →
  404 `not_found` (unknown or expired); other non-2xx → `upstream_http_error` (status and
  upstream `error_type`/`detail` preserved, 422 `detail[]` messages joined). Poll starts at
  `poll_ms` (default 1000 ms), backs off ×1.5 to a cap of `max(poll_ms, 2000)` ms, bounded
  by a 240 s budget inside the host `media_ms` default 300 s; expiry → 504 `timeout` with
  the request id and `status_url`. A done request fetches `GET <response_url>` → HTTP 200
  JSON output returned as one `text` content block (raw JSON text) with `measures.calls = 1`
  and `measures.usd = <static estimate>`. No `image` content block is emitted: fal outputs
  URLs, and an MCP image block needs base64 `data` plus the media host (e.g.
  `v3b.fal.media`) in the allowlist. 404 on the result → 404 `not_found`.
- **`video_get`** follows the aimlapi read pattern (D122): `id` (`request_id`), optional
  `status_url`, `response_url`, `endpoint_id` (default `fal-ai/pixverse/v6/text-to-video`).
  With `status_url` absent it derives `{base_url}/{owner}/{app}/requests/{id}[/status]`
  where owner/app are the first two path segments of `endpoint_id`; explicit URLs win. A
  pending status returns the queue status JSON; `COMPLETED` fetches `response_url` and
  returns the model output JSON. Read-only: `measures.calls = 1`, no `measures.usd`.
- **Settings / hosts**: `api_key` (secret, required, no default), `base_url` (url, default
  `https://queue.fal.run`), `start_timeout_s` (number, default `30`; valid > 0 and ≤ 3600),
  `poll_ms` (number, default `1000`; valid 50–10000). **Hosts**: `["queue.fal.run"]` (no
  sync `fal.run`, no Platform API; a `base_url` on another host needs the allowlist).
  `install()` validates present settings only: absent `api_key` is tolerated with a warning
  (D87); present empty `api_key`, non-http(s) `base_url`, or out-of-range numbers →
  `provider_error{400, invalid_setting}`. `invoke` with no `api_key` → 400 `missing_setting`
  `api_key`.
- **Tests/wiring**: 17 provider-crate unit tests (descriptor/settings/entries/static price
  rules and `sort_price` math, upstream schema required fields and limits, contract-limit
  descriptor validation, settings validation, header building and seconds formatting,
  submit request building and required-field rejection, submit `QueueStatus` parsing and
  missing `request_id`/URL errors, 202/IN_QUEUE/COMPLETED/error/404 status classification,
  result output and error mapping, outcome envelope `calls`/`usd`, `video_get` URL
  derivation/explicit URLs/query-stripped fallback, submitted `response_url` fallback,
  backoff/timeout error, opaque envelope/entry parsing, HTTP error shapes). Workspace
  wiring: root `Cargo.toml` member (19); `workspace_deps` allowlist gains the crate;
  `AGENTS.md`, `README.md`, `spec/implementation-plan.md` verification commands list the
  build, the `cargo test -p atomic-router-provider-fal --lib` line and the new exclusions;
  `docs/architecture.md`, `docs/vision.md`, `spec/provider-contract.md`,
  `spec/data-shapes.md`, `spec/L2-components.md`, `spec/L4-tech.md` updated. **Live smoke**
  (temp config `/tmp/ar-fal-smoke`, unique ports, local install): plugin `active`, contract
  `atomic-router:provider@0.1.0`, hosts `["queue.fal.run"]`; admin `tools` listed all 8
  media entries with `sort_price` 0 / 0.000575 / 0.000575 / 0.003 / 0.004 / 0.004166667 /
  0.06 / 0.225; MCP `tools/list` exposed all 8; MCP `tools/call`
  `local_atomic_router_provider_fal__image_generate` with
  `{"prompt":"a red fox in snow, minimal flat illustration","image_size":"square","num_images":1}`
  returned a 512×512 image URL in 2.55 s (`isError: false`); record
  `01a2a501-3e5a-7208-81d6-ea438af751d9` (`mcp_tool`, `mcp`, `ok`) `cost_usd = 0.003`,
  attempt `media`/`image_generate` `usage = {"measures":{"calls":1.0,"usd":0.003}}`,
  `cost_usd = 0.003`. Re-run on the final build after EGM fixes: 2.41 s, record
  `01a2a514-22ce-756f-bca9-9bd3c7e3f4fe`, `cost_usd = 0.003`, same attempt `usage`.
  Live spend $0.009 total across three smoke runs (budget $0.05).

**Why.** Third provider module, media-only on an async queue API; covers the cheap
well-known fal jobs (image generate/edit, video generate/get, TTS, STT, upscale, background
removal) through the existing opaque machinery without changing the contract.

**Cost.** Prices are a dated static snapshot and several per-call estimates use nominal
quantities (1,000 chars TTS, 60 s STT, 1 compute-second upscale/rembg) — operators override
via `admin_tools_set_price`. No sync API, webhooks, cancel or `audio_generate` entry; the
`video_get` derived URL assumes the first two endpoint path segments are owner/app (explicit
`status_url`/`response_url` avoid the assumption).

---

## D127 — Monid tool provider module (`crates/provider-monid`)

*2026-12-24*

**Decision.** Add a fourth real guest wasm provider module, package
`atomic-router-provider-monid` (workspace member 20, `cdylib`, `wasm32-wasip2`, plain cargo
like D112; built wasm `target/wasm32-wasip2/release/atomic_router_provider_monid.wasm`). It
wraps the Monid tool gateway ("OpenRouter for agent tools") at `https://api.monid.ai`.

- **Surfaces**: opaque `tool` entries only (kind `tool`, invoked as `surface = tool`
  through the existing opaque envelope). Eight entries; no models, no chat / embedding /
  decision / media surface (`invoke` on any other surface → `provider_error{400,
  unsupported_surface}`). `describe()` is static (D119): no Monid call at describe, install
  or request time.
- **Entries, paths, inputs** (all paths relative to `base_url`, default
  `https://api.monid.ai`; OpenAPI snapshot 2026-12-23/24):

  | entry | upstream call | arguments → upstream |
  | --- | --- | --- |
  | `monid_discover` | `POST /v1/discover/endpoints` | `q` (required), `limit`, `category`, `min_score` → `minScore`, `readonly`, `tags`, `exclude_tags` → `excludeTags`, `include_unavailable` → `includeUnavailable`, `supports_x402` → `supportsX402`, `flatten` |
  | `monid_inspect` | `POST /v1/inspect` | `provider`, `endpoint` (both required) |
  | `monid_run` | `POST /v1/run` | `provider`, `endpoint` (required), `input` (`{body?, queryParams?, pathParams?}` validated as objects, unknown keys rejected), `max_cost_usd` → `maxCost` (default: the `max_cost_usd` setting), `tag` (default: the `tag` setting), `wait_ms` (0–55000, default 55000) |
  | `monid_run_get` | `GET /v1/runs/{runId}` | `run_id` (required, percent-encoded), `output` (`inline\|omit\|slice\|link`), `output_offset` → `outputOffset`, `output_max_bytes` → `outputMaxBytes` (both require `output=slice`) |
  | `monid_run_stop` | `POST /v1/runs/{runId}/stop` | `run_id` (required) |
  | `monid_balance` | `GET /v1/wallet/balance` | none |
  | `monid_catalog` | `GET /public/v1/endpoints` | `q`, `category`, `provider`, `limit`, `cursor`, `readonly`, `supports_x402` → `supportsX402`, `x402_network` → `x402Network`, `effects`, `tags`, `exclude_tags` → `excludeTags` |
  | `monid_whoami` | `GET /v1/auth/whoami` | none |

  All entries are kind `tool`, tags `["monid", …, "tools"]`, `output_schema: null`, and
  priced `[{"measure":"calls","rate":0,"per":1},{"measure":"usd","rate":1,"per":1}]`
  (aimlapi opaque pattern, D121): `sort_price` is `1 × 0 / 1 = 0`; actual cost is reported
  as `measures.usd` and the router computes `cost_usd = usd × 1.0 / 1.0`.
- **Run / poll semantics** (`monid_run`): a run body (JSON object with non-empty string
  `runId` and string `status`) is accepted on any HTTP status — a synchronous `/v1/run`
  mirrors the provider's own HTTP status, so a `COMPLETED` run with a non-2xx provider
  response arrives as 4xx/5xx with the run body. `COMPLETED` returns the run JSON as one
  text content block (`is_error = true` when `providerResponse.httpStatus` is outside
  200–299); `FAILED`, `TIMED_OUT`, `STOPPED` return the run JSON with `is_error = true`;
  `BLOCKED` (HTTP 200) is `provider_error{402, "blocked", reason}`. A `202` `RunAccepted`
  or a pending body (`READY`, `RUNNING`, `STOPPING`) is polled with `GET /v1/runs/{runId}`
  at 1 s backing off ×1.5 to 2 s, bounded by `wait_ms` (default 55000 ms, inside the host
  `tool_run_ms` 60 s deadline); a poll body that reaches `BLOCKED` is the same 402 error
  and a terminal poll returns its outcome. If the budget ends while pending the last run
  body (`runId`, `status`, …) is returned as a non-error text block with no `measures.usd`,
  so the agent can call `monid_run_get`; `wait_ms: 0` returns the accepted body
  immediately. `monid_run_get` returns the run JSON with the same `is_error` rule as a free
  read: `measures.calls = 1` only, no `measures.usd` (aimlapi `video_get` pattern, D122 —
  the run's cost is in the returned JSON and is reported once by `monid_run`).
  `monid_run_stop` returns the 202 `{runId,status:"STOPPING",message}` JSON (409 maps to a
  provider error); `monid_discover`, `monid_inspect`, `monid_balance`, `monid_catalog` and
  `monid_whoami` return the upstream JSON as text (`calls = 1`, no `usd`). No response
  retries; no request `Idempotency-Key` is generated.
- **Cost mapping**: `measures.usd` on `monid_run` reads the terminal run's `cost.value`
  (USD, finite, ≥ 0), else `billing.reportedCost` (`MICRO_DOLLAR` → `/1e6`, `USD` →
  value), else `0` when the declared `price.amount.value` is 0; absent when the run is
  pending or carries no cost. A live sync run reported `cost.value = 0.00015` and
  `billing.reportedCost = {value: 150, unit: "MICRO_DOLLAR"}` (same $0.00015).
- **Errors**: Monid error envelope `{code, message, errorCode, hints?}` → `provider_error
  {status: code (fallback HTTP status), code: errorCode (fallback "upstream_error"),
  message}` (message truncated at 500 chars); non-JSON non-2xx → `{status, "upstream_error",
  body or "Monid returned HTTP <status>"}`; 200 invalid JSON → 502 `upstream_error`; a
  `host http-fetch` transport failure → 502 `upstream_error`. `BLOCKED` → 402 `blocked`
  with `reason`; `400 MAX_COST_EXCEEDED`, `404 NOT_FOUND`, `410 ENDPOINT_RETIRED` (the 410
  body carries `deprecation`), `429 RATE_LIMITED` pass through with status + `errorCode`.
- **Settings / hosts**: `api_key` (secret, required, no default), `base_url` (url, default
  `https://api.monid.ai`), `max_cost_usd` (number, default `0.5`, valid 0–1000, rounded to
  at most 6 decimals as `maxCost`; a per-call `max_cost_usd` overrides it), `tag` (string,
  optional, default none; valid 1–128 printable ASCII, no `#`, no leading/trailing space,
  trimmed; a per-call `tag` overrides it). **Hosts**: `["api.monid.ai"]` (the public
  registry `/public/v1/endpoints` is on the same host; a `base_url` on another host needs
  the allowlist). `install()` validates present settings only: absent `api_key` tolerated
  with a WARN (D87); present empty `api_key`, non-http(s) `base_url`, out-of-range
  `max_cost_usd` or invalid `tag` → `provider_error{400, invalid_setting}`. `invoke` with
  no `api_key` → 400 `missing_setting`. Bearer auth `Authorization: Bearer <api_key>`,
  `Accept: application/json`, `Content-Type: application/json` on POST; the configured key
  is never logged or returned.
- **Bundled skill**: the descriptor carries one skill `monid` (owner = the plugin slug,
  served as `skill://<owner>/monid/SKILL.md`; `crates/provider-monid/SKILL.md`, frontmatter
  `name: monid` + description) covering the discover → inspect → run loop, `maxCost` budget
  rules (`max_cost_usd`, show the inspected price before expensive runs), run status /
  `monid_run_get` / `monid_run_stop`, `monid_balance` / `monid_catalog` / `monid_whoami`,
  and error handling. This is the first provider module with a bundled skill. The MCP
  `initialize` instructions now state that installed plugins may declare skills listed by
  `skills/list` under `skill://<owner>/<skill>/SKILL.md` (the static instructions cannot
  enumerate plugin skills).
- **Tests/wiring**: 30 provider-crate unit tests (entry set/lookup, kind `tool` only,
  `calls 0` + `usd 1.0/1.0` price rules and `sort_price` 0, input schemas and required
  fields, contract-limit descriptor validation incl. skill frontmatter, settings validation
  and tag/max-cost helpers, request shapes for all eight entries, discover/run/catalog
  argument validation, cost parsing `cost` → `billing.reportedCost` → free price, run
  outcome `is_error` rules, BLOCKED 402, status classification, HTTP 200/202/4xx run-body
  vs error-envelope handling, poll-response run-body precedence, envelope fallbacks,
  free-read no-`usd`, pending outcome `{runId,status}`, backoff constants, opaque
  envelope/entry parsing). Workspace wiring:
  root `Cargo.toml` member (20); `workspace_deps` allowlist gains the crate and 20
  members; `AGENTS.md`, `README.md`, `spec/implementation-plan.md` verification commands
  list the build, the `cargo test -p atomic-router-provider-monid --lib` line and the new
  exclusions; `docs/architecture.md`, `docs/vision.md`, `spec/provider-contract.md`,
  `spec/data-shapes.md`, `spec/L2-components.md`, `spec/L4-tech.md` updated. **Live
  smoke** (temp config `/tmp/ar-monid-smoke`, port-0 listeners, local install, budget
  $0.02): plugin `local:atomic_router_provider_monid` (`slug
  local_atomic_router_provider_monid`) `active`, contract `atomic-router:provider@0.1.0`,
  hosts `["api.monid.ai"]`; admin `tools` listed all 8 `tool` entries with `sort_price` 0;
  MCP `tools/list` exposed all 8 `local_atomic_router_provider_monid__monid_*` tools;
  `skills/list` and `resources/list` listed
  `skill://local_atomic_router_provider_monid/monid/SKILL.md` and `resources/read` returned
  SKILL.md (4,121 bytes / 4,067 characters); `monid_discover` (free) returned `litescrape
  /greenhouse/jobs` at $0.00015; `monid_inspect` (free) returned `method: GET`, required
  `["board"]`, price $0.00015; `monid_balance` returned the wallet balance / held;
  `monid_run` with `{"provider":"litescrape","endpoint":"/greenhouse/jobs","input":{"queryParams":{"board":"cloudflare","limit":3}},"max_cost_usd":0.00015}`
  returned `COMPLETED`, 3 jobs, `providerResponse.httpStatus` 200, `cost.value = 0.00015`,
  `billing.reportedCost = {value: 150, unit: "MICRO_DOLLAR"}` (`isError: false`); record
  (`mcp_tool`, `mcp`, `ok`) `cost_usd = 0.00015`, attempt `tool`/`monid_run` `usage =
  {"measures":{"calls":1.0,"usd":0.00015}}`, `cost_usd = 0.00015`; `monid_run_get`
  returned the same completed run and its record reported `calls: 1.0` only, `cost_usd =
  0`. Re-run on the final build after EGM fixes (poll clock before POST, poll run-body
  precedence): discover 1.32 s, inspect 0.40 s, balance $65.64211 / held $0.07433, run 6.05
  s, runId `01MAJJHMVKKGY4AMWQQ8EXWKPX`, record
  `01a2a528-d20e-7352-867a-fa5042b21171` `cost_usd = 0.00015`, same attempt usage; run_get
  0.44 s, record `01a2a528-e9b3-74b3-85b2-cea05d463450` `cost_usd = 0`. Live spend $0.00015
  per smoke pass ($0.00045 across three passes, budget $0.02). **EGM**: fresh-context
  review found 1×P2 (poll budget started after the POST) and 3×P3 (poll run-body
  precedence, ADR byte count, `spec/data-shapes.md` `instructions` bullet) — all fixed;
  30 unit tests.

**Why.** Fourth provider module and the first `tool`-only one: Monid is a discovery +
pay-per-call gateway, so the plugin exposes the generic discover → inspect → run loop
rather than fixed endpoints, with a bundled skill teaching the loop and the cost cap.

**Cost.** `monid_run` can return a pending run when an async endpoint outlives the 55 s
poll budget; its cost is then visible only in the `monid_run_get` JSON, not as a router
`measures.usd` (D122 read pattern). `maxCost` is an estimate gate, not a hard ceiling for
metered/per-result endpoints. Prices are per-endpoint upstream data, not in the catalog
(`sort_price` 0, cost comes from `measures.usd`); operators can override with
`admin_tools_set_price`.

## D128 — Jobs API plugin (`crates/provider-jobs`)

*2026-12-24*

**Decision.** Add a fifth guest wasm provider module, package
`atomic-router-provider-jobs` (workspace member 21, `cdylib`, `wasm32-wasip2`, plain cargo
like D112; built wasm `target/wasm32-wasip2/release/atomic_router_provider_jobs.wasm`):
**our own Jobs API** — a whole job-hunt workflow as one plugin, not a provider connector.
It is not Treg (no Treg token exists): job data comes from Monid, the LLM steps from
OpenRouter, and the flow is taught by a bundled `jobs` skill. Plugin descriptor/skill
naming is `jobs` throughout (entries `jobs_*`; skill owner = plugin slug, served at
`skill://<owner>/jobs/SKILL.md`, D65/D127).

- **Surfaces**: seven opaque `tool` entries only (kind `tool`, `surface = tool` through the
  existing opaque envelope); no models. `describe()` is static (D119); no upstream call at
  describe/install/request-setup time. Every tool has a real `input_schema` **and**
  `output_schema` (JSON objects), `additionalProperties: true`, tags `["jobs", …, "tools"]`,
  and the aimlapi/monid price rules `[{"measure":"calls","rate":0,"per":1},
  {"measure":"usd","rate":1,"per":1}]` (`sort_price` 0; real spend is `measures.usd`).

| entry | upstream | arguments → result |
| --- | --- | --- |
| `jobs_interview` | 1 OpenRouter chat call | `{answers?: string\|object, profile?: object, focus?}` → `{done, next_questions[], profile_update, profile, model, cost_usd}`. One incremental interview step: 2–4 next questions, a partial `profile_update`, and the merged `profile` (deep merge: objects recurse, non-empty arrays replace, empty arrays/null do not wipe). `next_questions` may be an array or string; when it is absent or empty, a singular `next_question` is accepted; `done` is true only when no questions remain (or the model says so). Never invents facts. |
| `jobs_resume` | 1 OpenRouter chat call | `{profile (required), job?, instructions?}` → `{markdown, missing[], tailored, job\|null, model, cost_usd}`. Truthful markdown resume; tailors to `job`; `[MISSING: …]` + `missing[]` flag absent profile data. JSON `{markdown, missing}` with raw/fenced-markdown fallback and truncated-JSON string salvage. |
| `jobs_search` | Monid `POST /v1/run` `litescrape /indeed/search` (default) or `litescrape /linkedin/jobs` | `{title?, keywords?, location?, remote?, limit? (1–50, default 10), source?: "indeed"\|"linkedin", country?}` → `{source, query, location, remote, jobs[{id,title,company,location,remote,url,apply_url?,source,posted_at?,salary?,description?(truncated at 400 chars + …)}], count, has_more, run_id, cost_usd}`. `title`/`keywords` joined into `q`; Indeed maps `limit`, `workplace: "remote"` when `remote`, two-letter `country`; LinkedIn maps `page: 1`, `remote: "remote"`, no limit (10/page). Pending after the poll budget → `{pending:true, status, run_id, jobs:[]}`. |
| `jobs_match` | 1 OpenRouter chat call | `{resume?\|profile?, jobs[] (1–30), limit? (1–30, default 10)}` → `{matches[{id,title,company,score(0–100 int),reason,job}], count, total_jobs, model, cost_usd}`. Each job gets a unique key (its `id`/`job_id`, else `job-<i>`), the LLM returns `{matches:[{key,score,reason}]}`, scores are clamped/rounded and sorted descending (ties keep input order), top `limit` returned with the original job. |
| `jobs_salary` | Monid `indeed /get_salary_info` ($0.02) or 1 OpenRouter chat call | `{title (required), location?, source?: "auto"\|"monid"\|"estimate"}` → `{estimate, source: "monid"\|"llm", title, location, currency, range?, national?, related_titles[], display_location?, notes?, run_id?, model?, cost_usd}`. `auto`: Monid when `monid_max_cost_usd >= 0.02`, else LLM estimate; a `MAX_COST_EXCEEDED` in `auto` falls back to the estimate. Monid output is compacted to the local/national YEARLY min/median/max/mean/data_points + up to 6 related titles (the raw Indeed body is ~300 KB). The LLM path is always `estimate: true` with `range{low,median,high,period}` (low>high swapped, median clamped). |
| `jobs_cover` | 1 OpenRouter chat call | `{resume (string\|object) (required), job (required), profile?, instructions?}` → `{cover_letter, missing[], job, model, cost_usd}`. 150–250 word truthful letter; JSON `{cover_letter, missing}` with markdown fallback/salvage. |
| `jobs_submit` | none (free, no key needed) | `{job (required), resume (required), cover_letter?, profile?}` → `{submitted:false, attempted:false, channel:null, status:"prepared", reason, to{company,role,url,email}, subject, fields{name,email,phone,location,links,resume,cover_letter?}, resume, cover_letter, answers{…, job_questions?}, next_step, job}`. Assembles the application package and gives a precise next step naming only the fields actually present (open the apply URL and paste them, else email, else the careers page). `job.questions[]` are answered from the profile where possible (`name`, `email`, `phone`, `location`, LinkedIn/website links, `salary_min`, `work_authorization`, `remote`) and `null` otherwise. |

- **Upstream choices, live-verified 2026-12-24** (Monid catalog `GET
  /public/v1/endpoints?category=jobs&limit=100` → `total: 81`; `/v1/inspect` free):
  - `litescrape /indeed/search` — **$0.00015/call**, sync, ~4–6 s; queryParams
    `q`(optional), `location`, `limit` 1–100, `workplace` `remote|hybrid`, `country` (2
    letters, default US), plus salary/filter fields. Returns `jobs_results[]`
    (`job_id,title,link,company_name,location,description,salary,posted_at,apply_link,…`)
    and pagination tokens. Chosen as the default source (fast, supports `limit`).
  - `litescrape /linkedin/jobs` — **$0.00015/call**, sync, observed 27 s; queryParams
    `q` (required), `location`, `remote` `all|hybrid|onsite|remote`, `page` 1–40 (10 per
    page, no `limit`). Returns `jobs[]` (`job_id,title,link,company,location,posted_at`).
    Chosen as `source:"linkedin"` (different inventory + remote filter).
  - `indeed /get_salary_info` — **$0.02/call**, async `202` (polled via
    `GET /v1/runs/{runId}`, terminal ~2–3 s); queryParams `job_title` (required),
    `location?`. Output `{status:"success", data:{localSalaryAggregate, nationalSalaryAggregate,
    relatedTitlesResponse, …}}` with per-period ranges; normalized to `range`/`national`/
    `related_titles` as above. Indeed resolves ambiguous locations in its own markets
    (live probe "Berlin" → Berlin, NH, US) — surfaced as `display_location`.
  - Rejected: `litescrape /google/jobs` ($0.00015, live probe returned provider HTTP 404,
    cost 0); `/greenhouse/jobs`, `/ashby/search`, `/lever/jobs` need a board/company;
    `/remoteok/jobs` has no location. No Monid endpoint submits a job application:
    `wellfound /get_job_application_form` ($0.10) returns a form, not a submission, and
    exceeds the default cap. **`jobs_submit` therefore does not submit** — `submitted:
    false`, `attempted: false`, `channel: null`, `status: "prepared"`, `reason` says why,
    and `next_step` tells the agent/user exactly what to do. A real submission channel is
    a genuine gap, not faked.
  - OpenRouter `POST {llm_base_url}/chat/completions`, model default
    **`deepseek/deepseek-v4.1-flash-1214`** — live `GET /api/v1/models` 2026-12-24:
    prompt $0.02 / completion $0.10 per 1M tokens, 1,048,576 ctx, `response_format`
    supported. Request body `{model, messages[system,user], max_tokens (setting
    `llm_max_tokens`, default 2048), temperature: 0.2, response_format:{type:"json_object"}}`;
    non-streaming only, no tools, no retries. Observed live costs per call: $0.000042–$0.000366
    (provider routing and reasoning tokens vary the actual charge; reported from
    `usage.cost`). The default was raised from 1200 to 2048 after a live cover-letter call
    was cut off mid-JSON at 1200 (reasoning tokens count against `max_tokens`); truncated
    JSON strings are also salvaged.
- **Errors / timeouts**: Monid envelopes `{code, message, errorCode}` →
  `provider_error{status: code (100–599, else HTTP), code: errorCode || "upstream_error",
  message}`; a run body wins on any HTTP status; `BLOCKED` → 402 `blocked`; `FAILED` →
  502 `run_failed`, `TIMED_OUT` → 504 `timeout`, `STOPPED` → 502 `run_stopped`; a
  terminal run with a non-2xx `providerResponse.httpStatus` → that status
  `upstream_error`. OpenRouter `{error:{code,message}}` (any HTTP status, including a 2xx
  error body → 502 unless the code is a real 4xx/5xx) → `provider_error{status, code:
  error.code || error.type || "upstream_error", message}`; non-JSON bodies carry the HTTP
  status and text. Host transport errors match timeout-shaped text → `{504, "timeout"}`,
  else `{502, "upstream_error"}`. Billed post-call failures — a terminal failed Monid run
  or an invalid/empty LLM answer (`{502, "llm_bad_output"}`) — come back as an
  `is_error: true` opaque result whose text is the same `{status, code, message}` JSON and
  whose `measures.usd` is the call's cost, so the spend is still recorded (monid
  `run_outcome` pattern). A Monid `202`/pending run is polled with `GET /v1/runs/{runId}`
  at 1 s → ×1.5 → 2 s within a 45 s budget counted from before the POST (inside the host
  60 s `tool_run_ms` deadline), with each sleep clamped to the remaining budget; still
  pending after the budget returns `{pending:true, run_id, status}` with no `measures.usd`.
  Keys are never logged or returned; `Authorization: Bearer` on both upstreams.
- **Settings / hosts**: `monid_api_key` (secret, required), `openrouter_api_key` (secret,
  required), `model` (string, default `deepseek/deepseek-v4.1-flash-1214`),
  `monid_max_cost_usd` (number, default `0.05`, valid 0–1000, sent as Monid `maxCost`,
  rounded to 6 decimals), `monid_base_url` (url, default `https://api.monid.ai`),
  `llm_base_url` (url, default `https://openrouter.ai/api/v1`), `llm_max_tokens` (number,
  default `2048`, integer 1–32768). **Hosts**: `["api.monid.ai", "openrouter.ai"]`.
  Every Monid run carries `tag: "atomic-router-jobs"`. `install()` validates present
  settings only (absent → tolerated + WARN for missing keys, D87); `invoke` checks the
  key a tool actually needs (`jobs_search`/salary-Monid → `monid_api_key`; LLM tools →
  `openrouter_api_key`; `jobs_submit` → neither), missing → 400 `missing_setting`.
- **Bundled skill**: one skill `jobs` (`crates/provider-jobs/SKILL.md`, frontmatter
  `name: jobs` + description) with the 8-step flow — interview loop → `profile.md` →
  `jobs_resume` → `jobs_search` → `jobs_match` → optional `jobs_salary` → tailor
  (`jobs_resume` + `jobs_cover`) → `jobs_submit` (show the package, get consent; if
  `submitted:false`, execute `next_step`) — plus cost rules ("say the price before any
  call over $0.01", `monid_max_cost_usd` cap, prefer estimate over the $0.02 salary call)
  and truthfulness rules (never invent experience; flag missing data; strict matching).
- **Tests / wiring**: 36 provider-crate unit tests — descriptor validity/limits, entry
  lookup, tool/manifest schemas (input+output), tags, `calls 0` + `usd` rules, settings
  validation and numeric parsing, runtime key requirements, opaque envelope/entry
  validation, Monid/OpenRouter request builders, Monid error mapping/run-body precedence/
  poll parsing/cost parsing/run failure classification, OpenRouter response parsing incl.
  content parts and `usage.cost`, error envelopes on any status, JSON output parsing
  (plain, fenced, prose, invalid), markdown fallback + truncated-JSON salvage, profile
  deep merge, interview result, search query mapping for indeed/linkedin, job
  normalization for both result shapes, match scoring/sorting/clamping, salary
  normalization on the Indeed aggregate shape, estimate validation, submission package
  assembly (URL/email/careers-page next steps, question answering). Workspace wiring:
  root `Cargo.toml` member 21; `workspace_deps.rs` allowlist + count 21; `AGENTS.md`,
  `README.md`, `spec/implementation-plan.md` verification commands (build + `cargo test
  -p atomic-router-provider-jobs --lib` + excludes); `docs/vision.md`,
  `docs/architecture.md`, `spec/provider-contract.md`, `spec/data-shapes.md`,
  `spec/L2-components.md`, `spec/L4-tech.md`, `spec/glossary.md` updated.
- **Live smoke** (temp config `/tmp/ar-jobs-smoke`, ports 49368/49369/49370, debug
  router, local install, budget $0.05): plugin `local:atomic_router_provider_jobs`
  (`slug local_atomic_router_provider_jobs`) `active`, contract
  `atomic-router:provider@0.1.0`, hosts `["api.monid.ai","openrouter.ai"]`; admin
  `/tools` listed 7 `tool` entries with `sort_price` 0, output schema object and `calls
  0.0` + `usd` rules; MCP `tools/list` exposed all 7
  `local_atomic_router_provider_jobs__jobs_*`; `skills/list` + `resources/list` listed
  `skill://local_atomic_router_provider_jobs/jobs/SKILL.md`, `skills/get` returned it and
  `resources/read` returned the `SKILL.md` (5,443 characters / 5,471 bytes) containing
  the tool names and the location note; MCP `initialize` instructions mention skills. Through MCP `tools/call`, all seven tools returned
  `isError:false` (record ids):
  `jobs_interview` 4.7 s, 3 next questions, merged profile, cost $0.00010036
  (`01a2a53c-d5f4-7052-9d02-a055e4179628`);
  `jobs_resume` 3.1 s, markdown + 5 `missing`, $0.0000633
  (`01a2a53c-e837-7309-9fd3-5ea4a884f5ad`);
  `jobs_search` 5.9 s, 3 Indeed remote jobs, runId `01MAJKSXECC3J3T9WBME03TXB7`, $0.00015
  (`01a2a53c-f43d-75ee-9363-4ea5b5e3e9db`);
  `jobs_match` 2.2 s, 3 scores sorted 58/56/34, $0.00020385
  (`01a2a53d-0b59-7274-9177-69d4d83ebff1`);
  `jobs_cover` first call (with the 1200-token default) $0.00036606
  (`01a2a53d-13d1-7219-a878-14abed366c3f`) and after the 2048-token fix $0.00004222
  (`01a2a53e-a465-756c-bd44-1d646ac4ac2e`, 1,019-char letter);
  `jobs_submit` 0.02 s, `submitted:false`, to url
  `https://jobs.ashbyhq.com/thyme-care/…`, subject
  `Application for Senior Software Engineer at thyme care — Ada Lovelace`, fields
  name/email/location/resume/cover_letter, answers incl. salary/remote, next_step opens
  the URL, cost 0 (`01a2a53d-2837-7611-9141-de9cc3faff31`);
  `jobs_salary` 10.1 s, Monid `indeed /get_salary_info`, runId
  `01MAJKTCNWGWE09CJMJ0ZXEV71`, `estimate:false`, yearly range
  $71,796–$91,438 (median $81,024, 5 points), national median $136,936, 6 related titles,
  `display_location: "Berlin, NH"`, cost $0.02 (`01a2a53d-2847-73e7-a80c-763df99cb9ab`).
  Records sum $0.02088357 (incl. the truncated-cover retry); plus exploratory Monid
  probes (LinkedIn $0.00015 + Indeed remote $0.00015 + salary shape probe $0.02) and one
  direct OpenRouter diagnosis call ($0.000255044). **Final-build re-check after the EGM
  fixes** (same router, wasm reinstalled, cheap tools only): `jobs_interview` 4.1 s,
  $0.00014768 (`01a2a549-e8a9-75be-992a-882f09bd38ec`); `jobs_search` 6.5 s, 2 jobs,
  $0.00015 (`01a2a549-f8ac-7762-bba2-81843aa4759e`); `jobs_match` 2.9 s, 2 scores 64/63,
  $0.00018647 (`01a2a54a-1202-7722-beca-f5f28c60c97e`); `jobs_submit` 0.02 s, next_step
  lists only present fields (no `fields.phone`/`fields.links`), $0
  (`01a2a54a-1d51-7141-9ede-ac2e587f75f7`); `jobs_salary source:estimate` 2.5 s,
  `estimate:true` range 60000–110000 (median 80000), $0.00012352
  (`01a2a54a-1d61-755f-ac6e-29bde2ce5137`) — re-check sum $0.00064989. **Total live
  spend $0.042130724** (budget $0.05).
- **EGM**: one fresh-context reviewer found 2×P2 + 5×P3, all fixed: (P2) the 45 s Monid
  poll budget started after the POST and sleeps were unclamped → clock now starts before
  the POST, sleep clamped to remaining; (P2) terminal-run failures dropped the run's cost
  → `MonidRun { run, cost, failure }` + `Outcome::error` (`is_error` with `measures.usd`);
  (P3) billed LLM parse/validation errors lost cost → same billed-error `Outcome`; (P3)
  singular `next_question` ignored when `next_questions` was `[]`/string → both handled;
  (P3) `next_step` named absent fields → lists only present `fields.*`; (P3) doc header
  D-range/count drift (`architecture.md`, `vision.md`, `implementation-plan.md`); (P3)
  README "slug" wording, ADR skill byte count and description length — all corrected.
  36 unit tests.

**Why.** Atomic-router's first plugin that is a whole workflow rather than a provider
connector: seven tools + a bundled skill + two upstreams (Monid job data, OpenRouter LLM)
behind one descriptor, with real prices and a truthful, consent-gated submit step. It is
the flagship example of "a plugin is a whole workflow, not just a provider".

**Cost.** `jobs_salary` Monid path is $0.02/call (the only title+location salary endpoint
found; the LLM estimate is the cheap fallback, clearly `estimate:true`). `jobs_search` is
$0.00015/call. The LLM steps are one cheap chat call each; provider routing and reasoning
tokens make the actual charge vary (~$0.00004–$0.0004 observed). `jobs_submit` cannot
submit (no Monid apply endpoint): `submitted:false` is the honest result, with the exact
next step returned for the agent or user to execute. No retries; a pending Monid search
returns `pending:true` + `run_id` instead of hanging past the tool deadline.

---

## D129 — System-prompt injection: the router instruction

*2026-12-24*

**Decision.** Every chat request gets a short router-owned instruction prepended as the
first system message, controlled by a new boot config section:

```toml
[system_prompt]
enabled = true             # false = inject nothing
text    = ""               # "" = built-in default text built from mcp_url
mcp_url = ""               # "" = derived from the bound [listen].mcp listener
```

- **Effective MCP URL.** `mcp_url` when non-empty; otherwise `http://<host>:<port>/mcp`
  derived from the bound `[listen].mcp` listener: wildcard hosts become loopback
  (`0.0.0.0` → `127.0.0.1`, `::` → `[::1]`), IPv6 literals are bracketed, and a port-0
  listener uses its OS-assigned bound port.
- **Default text** (`default_system_prompt_text`, 266 chars at the default `8788` URL, tested
  ≤ 400): `This request is routed through atomic-router. The router exposes an MCP server at
  <mcp_url> with tools and skills: read the atomic-router skill
  (skill://router/atomic-router/SKILL.md) and use search_tool to discover tools, models
  and how to use them.` A non-blank `text` replaces it verbatim.
- **Injection point.** `ingress::prepare` after `decode_chat_request`, before the catalog
  tool merge and before planning: prepend `{role: "system", content: [{type: "text", text:
  instruction}]}` to the normalized request's `messages`, so it is the first system message
  before any client-provided system/developer message. It works identically for all three
  client wire formats (`/v1/chat/completions`, `/v1/responses`, `/v1/messages`) and for
  every provider module's upstream wire, in stream and non-stream, and in every tool-loop
  round (each round reuses the same normalized request, so the instruction appears once per
  payload). `translation::inject_system_prompt` owns the prepend and idempotency check.
- **Idempotency.** Nothing is added when the request's first message is already
  `role: "system"` and its concatenated text starts with the (trimmed) instruction — exact
  or prefix match — so a client that already carries it gets no second copy.
- **Chat only.** Decisions, embeddings, audio_tts, audio_stt and realtime have no system
  prompt and are untouched.
- **Validation.** `enabled` must be a boolean; `text` if non-empty must contain a
  non-whitespace character; `mcp_url` if non-empty must start with `http://` or `https://`,
  have a non-empty authority and contain no whitespace; bad values fail boot naming the key
  (`system_prompt.<key>`).

**Why.** The router sits in the inference path (MITM), and the client agent may not know
the router exists or that it exposes an MCP server with tools and skills. A short
instruction as the first system message makes the agent aware of the MCP endpoint, the core
`atomic-router` skill and `search_tool` without the client changing anything. Enabled by
default; `text`, `mcp_url` and `enabled` let the operator shape or disable it.

**Cost.** Every chat request (and every tool-loop round) carries one extra system message —
a small token cost and one extra system prompt before the client's own. This is a
deliberate configured exception to the transparency posture (D16, D60): the request
additions are now the catalog tool merge (D88) and the system-prompt injection (D129).
Disabled with `enabled = false`; a request that already starts with the instruction is
left unchanged.

**Refs.** D16, D47, D60, D88, D128; Q21; `spec/data-shapes.md` §2;
`spec/provider-contract.md` (chat request); `spec/L3-flows/llm-chat-request.md`;
`spec/glossary.md`; `crates/config/src/schema.rs`; `crates/translation/src/chat.rs`;
`crates/ingress/src/tool_loop.rs`; `crates/atomic-router/src/lib.rs`.

**Tests.** Config unit tests (defaults, types, validation, effective URL/text mapping,
wildcard/port-0); translation unit tests (first position in all 3 wire formats, idempotent
exact/prefix, no system message, no messages, blank instruction); integration
`crates/atomic-router/tests/p7_system_prompt.rs` (9 tests: all 3 client formats ×
stream/non-stream assert the injected first system message at the fake upstream before the
client system message; disabled absent; custom text; `mcp_url` override; `0.0.0.0:0`
wildcard maps to loopback; idempotent exact and prefix; tool-loop stream and complete keep
one copy in every round; embedding/decision/audio carry no injection; invalid config fails
boot naming the key). `p2_chat_stream_openai` updated to expect the injection before the
client user message. **EGM**: one fresh-context reviewer found 1×P2 + 3×P3 plus trailing
whitespace, all fixed: stale "nothing is injected into model requests" claims in
`spec/data-shapes.md` / `spec/L3-flows/mcp-skills.md` and the Q21 ledger row updated to
name D129; header citation/range drift (`data-shapes.md`, `provider-contract.md`,
`architecture.md`, `L2-components.md`); `valid_http_url` now rejects host-less authorities
(`http://:8788/mcp`, `http://?x`, `http://@/mcp`, bad ports/IPv6); a custom `text` is
inserted verbatim (trim only for the blank/prefix check); trailing whitespace removed.

---

## D130 — Hirebase tool provider module + the `jobs` skill (supersedes D128)

*2026-12-24*

**Decision.** Replace the D128 Jobs API plugin with a Hirebase plugin and keep the Jobs API
as a bundled `jobs` skill on top of its tools.

- **Remove `crates/provider-jobs`** (workspace member 21, package
  `atomic-router-provider-jobs`, seven `jobs_*` tools, Monid + OpenRouter, D128) and every
  workspace/docs mention of it; D128 stays in the ADR log (append-only). The old plugin's
  design (Monid job data, OpenRouter chat steps, a package-assembly `jobs_submit`) is
  superseded: the Jobs API workflow is now the `jobs` skill served with the Hirebase tools.
- **Add `crates/provider-hirebase`** (workspace member 21, package
  `atomic-router-provider-hirebase`, `cdylib`, `wasm32-wasip2`, plain cargo like D112;
  built wasm `target/wasm32-wasip2/release/atomic_router_provider_hirebase.wasm`). It
  wraps the Hirebase job-market data API at `https://api.hirebase.org` (auth header
  `x-api-key`).
- **Surfaces**: fourteen opaque `tool` entries only (kind `tool`, `surface = tool` through
  the existing opaque envelope); no models, no chat/embedding/decision/media surface
  (`invoke` on any other surface → `provider_error{400, unsupported_surface}`).
  `describe()` is static (D119): no Hirebase call at describe, install or request-setup
  time. Every entry has a real `input_schema` **and** `output_schema` (JSON objects),
  tags `["hirebase", …, "tools"]`, and the aimlapi/monid price rules
  `[{"measure":"calls","rate":0,"per":1},{"measure":"usd","rate":1,"per":1}]`
  (`sort_price` 0; real spend is `measures.usd`).

| entry | upstream call (relative to `base_url`) | `measures.usd` |
| --- | --- | --- |
| `hirebase_estimate` | `POST /v2/jobs/estimate` | 0 (free; returns `{cost}` — jobs a search would bill; `limit: 0` = total matches) |
| `hirebase_search_jobs` | `POST /v2/jobs/search` | jobs returned × 0.005 |
| `hirebase_neural_search` | `POST /v2/jobs/neural-search` (`vector` required: `query` / `job_ids` / `artifact_id` / `vectors` / `score_threshold`; `lexical` filters default `{}`) | jobs returned × 0.005 |
| `hirebase_get_job` | `GET /v2/jobs/{job_id}` (`return_markdown_description?`) | 0.005 (1 job) |
| `hirebase_lookup_jobs` | `POST /v2/jobs/lookup` (`urls` 1–100, each ≤ 2,048 chars) | jobs found (`jobs` array) × 0.005; `not_found` is free |
| `hirebase_insights` | `POST /v2/jobs/insights` (search filters + `top_companies_limit` 1–50) | 0.01 (1 insights call; uses no jobs allowance) |
| `hirebase_salary_benchmark` | `POST /v2/jobs/salary-benchmark` (`public_url` or `job_title`; `days_ago` 1–365; `wait_ms` 0–40000, default 30000, stripped from the body) then polls `GET /v2/tasks/{id}` | 0.25 (0 when the task is `failed`/`canceled` — Hirebase refunds failed benchmarks) |
| `hirebase_task_status` | `GET /v2/tasks/{task_id}` | 0 (free read; `is_error` when `state` is `failed`/`canceled`) |
| `hirebase_search_companies` | `POST /v2/hirebase/companies/search` | companies returned × 0.01 |
| `hirebase_get_company` | `GET /v2/hirebase/companies/{company_slug}` | 0.01 (1 company) |
| `hirebase_company_jobs` | `GET /v2/hirebase/companies/{company_slug}/jobs` (`page`, `limit`, `sort_by`, `sort_order`, `job_board`, `job_category`) | jobs returned × 0.005 |
| `hirebase_embed_resume` | `POST /v2/resumes/embed` (multipart `file`; args `text` or `file_base64` + `filename`/`mime_type`, 5 MB max, MIME inferred from the filename; `text` sent as `text/plain`) | 0.002 |
| `hirebase_job_categories` | `GET /v2/jobs/data/categories` | 0 |
| `hirebase_industries` | `GET /v2/jobs/data/industries`, or `GET /v2/jobs/data/subindustries?industry=…` when `industry` is given | 0 |

- **Schemas source.** Hirebase OpenAPI 2.0.0 (`https://www.hirebase.org/docs/openapi.json`)
  plus the endpoint Markdown pages under `https://www.hirebase.org/docs/api-reference/…`
  and the guides (`authentication`, `quickstart`, `guides/search-jobs`,
  `guides/choosing-the-right-api`, `billing/usage-headers`, `errors`), fetched
  2026-12-24. Tool arguments mirror the upstream JSON bodies; path/query parameters are
  surfaced as arguments (`job_id`, `task_id`, `company_slug`, …). The schemas carry the
  documented fields, enums and limits (`limit` 1–100, `top_companies_limit` 1–50,
  `days_ago` 1–365, `urls` maxItems 100, `window` limits) and the documented response
  fields (`SearchJobsResponse`, `JobDetailResponse`-shaped job object, `Task`, company
  responses, embedding result, reference lists) with `additionalProperties: true` where
  the upstream is open. Local validation returns 400 `invalid_request`; unknown filters
  still reach Hirebase and return its 422.
- **Settings / hosts**: `api_key` (secret, required, no default; sent as `x-api-key`),
  `base_url` (url, default `https://api.hirebase.org`). **Hosts**: `["api.hirebase.org"]`.
  `install()` validates present settings only: absent `api_key` tolerated with a WARN
  (D87); present empty `api_key` or non-http(s) `base_url` → `provider_error{400,
  invalid_setting}`. `invoke` with no `api_key` → 400 `missing_setting`. JSON POSTs carry
  `x-api-key`, `accept: application/json`, `content-type: application/json`; the multipart
  resume embed carries `multipart/form-data; boundary=…` (a fixed boundary, no `host-api`
  call in the builder). The key is never logged or returned.
- **Errors**: Hirebase uses FastAPI-style bodies `{detail: string}` (422: `{detail: [
  {loc, msg, …}]}`) plus response headers `X-Billing-Code` (`auth_required`,
  `feature_missing`, `limit_exceeded`, `insufficient_balance`, `spend_limit_reached`,
  `overage_cap_reached`, `free_estimate_limit`) and body `code` (`hm_addon_required`,
  `payment_failed`, `job_not_found`, …). Mapping to `provider_error{status, code,
  message}`: `status` = HTTP status; `code` = `X-Billing-Code` header (case-insensitive),
  else body `code`/`error`, else a status default (`400 bad_request`, `401 unauthorized`,
  `402 payment_required`, `403 forbidden`, `404 not_found`, `422 validation_error`,
  `429 rate_limited`, 5xx `upstream_error`); `message` = `detail` string, or a 422
  `detail` array formatted `loc: msg` joined with `; `, else body `message`, else the
  trimmed body text, else `Hirebase returned HTTP <status>` (500-char cap). A 2xx body
  that is not JSON → 502 `upstream_error`; a host `http-fetch` failure → 504 `timeout`
  when timeout-shaped, else 502 `upstream_error`. No retries. 401 with
  `X-Billing-Code: auth_required` keeps code `auth_required` (live: `limit_exceeded` and
  `not_found` were observed through MCP `isError` results).
- **Pricing / usage rule.** `measures.calls = 1` on every call and `measures.usd` from
  Hirebase's published per-unit prices (rounded to 6 decimals): jobs $0.005 each (count of
  `jobs` returned for search / neural / lookup / company jobs; 1 for `get_job`), companies $0.01 each (count of `companies` returned; 1 for
  `get_company`), insights $0.01 per request, salary benchmark $0.25 per accepted submit
  (0 when the task failed/canceled within the poll budget), resume embed $0.002, and
  exactly 0 for `estimate`, `task_status`, `job_categories`, `industries` (free
  endpoints). `measures.usd` is **list price**: the router records list-price cost even
  when the account's one-time Free allowance (1,000 jobs / 100 companies / 25 insights /
  5 salary benchmarks; 0 resume embeds) covered the call. A salary benchmark still
  pending after `wait_ms` reports 0.25 (billed on submit; a later failure is refunded
  upstream but not reflected in the recorded usage).
- **Dropped endpoints (and why).** `GET /v2/jobs/expired-jobs`: a sync feed for keeping a
  local mirror fresh; billed 0 on paid plans but 1 job per id on Free (10 ids per call by
  default) — plan-dependent, not reportable accurately in `measures.usd`, not used by the
  job-hunt skill. `POST /v2/jobs/contacts` (Hiring Manager): async task with 5 lifetime
  free lookups then paid add-on billing ($0.30/run + $0.05/email + $0.40/phone, settled
  on task finish); no accurate fixed price and the free-plan path is feature-gated.
  Resume upload/parse two-step (`POST /v2/resumes/upload/` → `POST /v2/resumes/{id}/parse`):
  replaced by the stateless one-call `hirebase_embed_resume` (parsed resume + 768-dim
  embedding). Balance/usage, exports, historical, webhooks, signals, tech-stack, company
  lists and coverage endpoints: out of scope for the job-hunt workflow. `hirebase_embed_resume`
  is implemented and unit-tested but could not be live-tested for success on the Free key
  (0 included resume embeds, $0 balance → live 429 `limit_exceeded`, no charge).
- **Bundled `jobs` skill**: one skill `jobs` (`crates/provider-hirebase/SKILL.md`, 7,970
  bytes; frontmatter `name: jobs` + description), served at
  `skill://<owner>/jobs/SKILL.md`. Flow: interview the user yourself (one question at a
  time) → `profile.md`; truthful resume (`resume.md`, never invent facts, optional
  `hirebase_embed_resume`); `hirebase_estimate` first (free) → `hirebase_search_jobs` /
  `hirebase_neural_search` with small limits → shortlist details (`hirebase_get_job`,
  `hirebase_lookup_jobs`, `hirebase_insights`); optional `hirebase_salary_benchmark` +
  `hirebase_task_status`; score/tailor per job; assemble the application package (resume
  + cover letter + answers + `application_link`) and hand off submission with explicit
  user consent — there is no submission channel yet, so the skill says so and tells the
  agent to execute the apply URL with its browser/email tool or give the user the
  package. Cost rules: estimate first; announce calls that spend the job allowance; keep
  limits small; 429 quota vs rate-limit handling; never submit without consent. The keys
  still needed for real submission are tracked in `docs/keys-needed.md`.
- **Tests / wiring**: 24 provider-crate unit tests — descriptor validity/limits (14 tool
  entries, 2 settings, hosts, skill frontmatter), entry lookup, real input/output schemas
  and required fields/limits, `calls 0` + `usd 1.0/1.0` price rules and `sort_price` 0,
  settings validation, request headers, search/estimate/insights bodies and validation,
  neural vector validation and `lexical` default, `get_job` URL encoding and Markdown
  query, lookup URL validation, salary benchmark body/`wait_ms` stripping/poll constants,
  task/company/reference requests, multipart resume body (text, base64, MIME inference),
  error mapping (detail string, 422 detail array, `X-Billing-Code`, body `code`, status
  fallbacks, non-JSON), success outcomes and `measures.usd` per endpoint, task state
  classification, opaque envelope validation, USD rounding, multipart layout, `checkout_url`
  in error messages, salary poll-error outcome, salary benchmark `anyOf`, 5 MB text limit.
  Workspace
  wiring: root `Cargo.toml` member 21; `workspace_deps.rs` allowlist + count 21;
  `AGENTS.md`, `README.md` (plugins table + Hirebase section + `docs/keys-needed.md`),
  `spec/implementation-plan.md` verification commands (build + `cargo test -p
  atomic-router-provider-hirebase --lib` + excludes); `docs/vision.md`,
  `docs/architecture.md`, `spec/provider-contract.md`, `spec/data-shapes.md`,
  `spec/L2-components.md`, `spec/L4-tech.md`, `spec/glossary.md` updated; new
  `docs/keys-needed.md`.
- **Live smoke** (temp config `/tmp/ar-hirebase-smoke`, ports 49420/49421/49422, debug
  router, local install, Free plan allowance): plugin
  `local:atomic_router_provider_hirebase` (`slug local_atomic_router_provider_hirebase`)
  `active`, contract `atomic-router:provider@0.1.0`, hosts `["api.hirebase.org"]`; admin
  `/tools` listed all 14 `tool` entries with `sort_price` 0, output schema object and
  `calls 0.0` + `usd` rules; MCP `tools/list` exposed all 14
  `local_atomic_router_provider_hirebase__hirebase_*` tools; `skills/list`, `skills/get`
  and `resources/read` served `skill://local_atomic_router_provider_hirebase/jobs/SKILL.md`
  (7,656 bytes / 7,607 chars at smoke time; the EGM-trimmed final file is 7,970 bytes /
  7,919 chars, digest `sha256:03925f82…`) containing the tool names. Through MCP `tools/call` (all `isError:false` unless noted; record ids):
  `hirebase_job_categories` 0.71 s, 39 categories, `usd 0`
  (`01a2a565-95f2-704e-b6ca-74386cb6e5ba`); `hirebase_industries` 0.51 s, 25 industries
  (`01a2a565-98b2-70ba-bdc0-5d3187d0a4d7`) and with `industry: "Tech, Software & IT
  Services"` 20 subindustries (`01a2a565-9ab5-72c1-a49d-4cd214601c89`), `usd 0`;
  `hirebase_estimate` `limit: 0` → `cost 8685` (`01a2a565-9ca2-7307-9156-ad1836d961ff`) and
  `limit: 3` → `cost 3` (`01a2a565-9f7c-756c-b4cb-1bcca14bbaf8`), `usd 0`;
  `hirebase_search_jobs` `job_titles:["Software Engineer"]`, `location_types:["Remote"]`,
  `limit: 3` 0.93 s → 3 jobs (G2i), `total_count 8685`, `usd 0.015`
  (`01a2a565-bf76-76c2-b6e2-63a30d9d4c02`); `hirebase_get_job` on the first `_id` with
  `return_markdown_description` 0.77 s → 2,208-char `description_markdown`, `usd 0.005`
  (`01a2a565-dd4e-7486-ad14-7fe892905361`); `hirebase_neural_search`
  `vector.query:"senior backend engineer … Python and Kubernetes, remote"` + Remote,
  `limit: 2` 2.14 s → 2 jobs, `usd 0.01` (`01a2a565-e051-7514-bb30-36a79cd7dea6`);
  `hirebase_lookup_jobs` with that job's `application_link` 0.60 s → 1 job, 1 match, 0
  not_found, `usd 0.005` (`01a2a565-e8b3-779f-a7ee-75895b47f7e2`); `hirebase_insights`
  Software Engineer + Remote, `top_companies_limit: 5` 1.67 s → headline total 8685,
  sample 500, median salary $165,000 USD, 100 % remote, top company Jobgether,
  `usd 0.01` (`01a2a566-0500-7073-8af6-f72982053f02`); `hirebase_salary_benchmark`
  `job_title:"Senior Software Engineer"`, US, `days_ago: 90` 17.23 s (polled to
  `finished`, task `42f19b64-2959-4495-b405-63bf1f6a728b`) → market count 646, p50
  $156,000 USD, confidence high, `usd 0.25` (`01a2a566-0b83-70c9-99bd-3b6f7e2954e0`);
  `hirebase_task_status` on that task 0.69 s → `finished` with result, `usd 0`
  (`01a2a566-6a0a-741c-94e8-1db614f70b97`); `hirebase_search_companies`
  `company_name:"G2i"`, `limit: 1` 0.75 s → 1 company (`g2i-inc`, total 3), `usd 0.01`
  (`01a2a566-6cb5-7513-a4c3-d91638ba41d7`); `hirebase_get_company` `g2i-inc` 0.84 s →
  profile, 0 jobs sample, `usd 0.01` (`01a2a566-6fa0-7454-ab30-063bba21becf`);
  `hirebase_company_jobs` `g2i-inc` `limit: 2` → 0 jobs, `usd 0`
  (`01a2a566-72ea-7255-910b-7700c13359b0`) and `g2i-ai` `limit: 2` 0.78 s → 2 jobs
  (`total_count 23`), `usd 0.01` (`01a2a566-93ed-749f-b15f-ba9d6036d754`);
  `hirebase_embed_resume` `text` 0.56 s → `isError:true` `{code:"limit_exceeded",
  message:"… included usage of 0 …"}` (Free includes 0 resume embeds; no charge)
  (`01a2a566-96f7-71c7-81cf-6cde5c2d08b1`); `hirebase_get_job` unknown `_id` 0.80 s →
  `isError:true` `{code:"not_found"}` (`01a2a566-9925-77a2-8063-fd1477b638be`).
  Records: 18 rows (16 ok, 2 error), `cost_usd` sum $0.325 = 9 jobs ($0.045) + 2
  companies ($0.02) + 1 insights ($0.01) + 1 salary benchmark ($0.25); every attempt
  usage is `{"measures":{"calls":1.0,"usd":…}}` matching the rule. Hirebase
  balance/usage after: jobs 9/1000 (991 left), companies 2/100 (98), salary benchmarks
  1/5 (4), insights 1/25 (24), resumes 0/0, balance $0 — the $0.325 is list price covered
  by the Free allowance, no balance charged. Router stopped; `/tmp/ar-hirebase-smoke`
  removed after the run. **Final-build re-check after the EGM fixes** (rebuilt wasm
  reinstalled in a fresh temp router, free calls only): `skills/list` + `resources/read`
  served the final 7,970-byte / 7,919-char `SKILL.md` (digest
  `sha256:03925f82…`), `hirebase_estimate` returned `{cost: 8688}`, and
  `hirebase_salary_benchmark` without `public_url`/`job_title` returned `invalid_request`.
- **EGM**: one fresh-context reviewer found 4×P2 + 5×P3, all fixed: (P2) the skill named
  `_id`/`id` instead of the argument names `job_id`/`task_id`; (P2) the embed output
  description and skill told the agent to pass the flat 768-number embedding as
  `vector.vectors` (which requires a list of vectors) → both now say
  `vector.vectors: [<embedding>]`; (P2) the skill claimed tool results carry
  `usage.measures.usd` (MCP returns the opaque content only) → reworded to estimate the
  spend from counts; (P2) a salary-benchmark poll failure after an accepted submit lost
  the $0.25 usage and task id → poll errors now return an `is_error` outcome with the
  last task, `task_id`, error and `usd 0.25`; (P3) the skill's skip condition named only
  `insufficient_balance` (the live Free answer was `limit_exceeded`); (P3)
  `checkout_url` was dropped from provider errors → appended to the message when present;
  (P3) the D96 supersession index gained the D128→D130 row; (P3) the 5 MB resume limit
  was not enforced for `text`; (P3) the salary benchmark input schema lacked `anyOf`
  (`public_url` | `job_title`). 24 unit tests.

**Why.** The user asked for Hirebase (live job data from employer career pages and ATSs)
instead of the Monid/OpenRouter Jobs API plugin: one provider module with real schemas,
real per-unit pricing and a bundled `jobs` skill that teaches the whole workflow —
interview → resume → estimate → search → match → salary/insights → tailor → application
package — without a second LLM upstream.

**Cost.** Prices are list price in `measures.usd` (Free allowance use is not discounted
in records); resume embed needs a paid balance (0 on Free); salary benchmark is $0.25
per call (5 included on Free) and a still-pending benchmark reports $0.25 until it is
known to have failed; expired-jobs and hiring-manager contacts are not exposed; no
submission channel — the skill hands the package off with consent (keys in
`docs/keys-needed.md`).

**Refs.** D48, D57, D62, D65, D66, D87, D90, D95, D119, D127, D128; `spec/provider-contract.md`;
`spec/data-shapes.md`; `spec/L2-components.md`; `spec/L4-tech.md`; `spec/implementation-plan.md`;
`spec/glossary.md`; `crates/provider-hirebase/src/{lib,tools}.rs`; `crates/provider-hirebase/SKILL.md`;
`docs/keys-needed.md`.

---

## D131 — Admin UI: a SolidJS + Tailwind v4 SPA embedded into the binary

The admin surface gets a browser UI packed into the same `atomic-router` binary (user
request 2026-12-24: "the admin functions need UI … solidjs SPA with tailwind styled after
aimlapi's frontend"). A single-page app lives under `ui/` and its build output is embedded
at compile time.

- **Stack**: `solid-js` 1.9.21, `@solidjs/router` 0.15.4, `vite` 7.3.8,
  `vite-plugin-solid` 2.11.17, `typescript` 5.9.3, `tailwindcss` 4.3.5 +
  `@tailwindcss/vite` 4.3.5, `class-variance-authority` 0.7.1, `clsx` 2.1.1,
  `tailwind-merge` 3.7.3; `ui/package-lock.json` is committed. No component library and no
  icon runtime.
- **Look**: D63's admin surface styled as a sibling of aimlapi.com's app.
  `ui/src/styles/tokens.css` is aimlapi-front's `app/assets/css/tokens.css` verbatim (HSL
  variable palette, light + dark, brand blue, success/warning/danger) and
  `ui/src/styles/main.css` copies its `@theme inline` mapping (same radius tokens, Inter
  font stack, focus ring utilities); `ui/src/components/ui` ports aimlapi-front's
  `app/components/ui` recipes (Button + button-variants, Input + input-variants, Label,
  Dialog, DropdownMenu, Tabs, Badge) from Vue to Solid with the same Tailwind classes.
  Light/dark toggle in the sidebar (`localStorage` `atomic-router.theme`, default
  `prefers-color-scheme`).
- **Pages — the whole admin surface (19 ops)**: Login; Overview (router status + quick
  stats from live data); Plugins list + install (source, optional pre-hook settings) +
  detail (record, descriptor models/tools/skills, settings, refresh, remove);
  Models (catalog, capabilities, operator price editor + reset); Tools & media (catalog,
  FTS search, schemas, operator price editor + reset); Settings (masked secrets, reveal,
  edit/clear per kind); Aliases (create/edit/delete); Records (kind/status/model/limit
  filters, `before` cursor Load more) + detail with attempts. All wired to
  `/api/v1/admin`, snake_case shapes exactly as `data-shapes.md` §6, error envelopes
  rendered as-is; no fake data.
- **Embedding**: crate `crates/admin-ui` (package `atomic-router-admin-ui`) embeds the
  committed build output `ui/dist` with `include_dir` 0.7.4
  (`include_dir!("$CARGO_MANIFEST_DIR/../../ui/dist")`). `ui/dist` (index.html + hashed
  `assets/*` + `favicon.svg`) is committed, so Rust builds and tests need no Node.
  `include_dir = "=0.7.4"` and `tower = "=0.5.3"` (`util`; `Router::oneshot` for the
  API/SPA dispatch) are added to `[workspace.dependencies]`. The crate depends only on
  `atomic-router-control`; `atomic-router` calls
  `atomic_router_admin_ui::admin_listener(control)` instead of
  `atomic_router_control::router(control)`; workspace member 22, allowlist updated.
- **Build pipeline**: `cd ui && npm ci && npm run build` (Vite → `ui/dist`, emptyOutDir);
  commit `ui/src` and `ui/dist` together. `npm run typecheck` (`tsc --noEmit`);
  `npm run dev` proxies `/api` to the admin listener at `127.0.0.1:8789`. The Rust
  verification sequence does not run Node (the committed dist is what gets embedded).

**Trade-off.** The committed hashed bundle (index.html 984 B, favicon.svg 397 B, JS
182,206 B, CSS 43,226 B — 226,813 B raw; release binary 47,835,040 → 48,299,616 B,
+464,576 B) sits in git and in the binary; in exchange the binary is self-contained and
the Rust build stays Node-free. Rebuilding the UI is a manual step when `ui/src` changes;
`crates/admin-ui/build.rs` emits `cargo:rerun-if-changed=../../ui/dist` so a rebuilt dist
actually recompiles the embedding crate, and `p7_admin_ui` pins `ui/dist` on disk to the
embedded copy. `ui/src/styles/main.css` imports Tailwind with `source(none)` and scans
only `ui/src` + `ui/index.html`, so the committed `ui/dist` never feeds the CSS scan and
the build is reproducible from source.

**Refs.** D51, D63, D75, D79, D93, D132; `ui/README.md`; `crates/admin-ui/src/lib.rs`;
`spec/L2-components.md`; `spec/L3-flows/admin-ui.md`; `spec/L4-tech.md`;
`spec/implementation-plan.md`; `crates/atomic-router/tests/p7_admin_ui.rs`.

---

## D132 — Admin listener serving and the SPA auth model

The admin listener (`[listen] admin`, default `127.0.0.1:8789`) serves the embedded SPA
next to the existing admin REST API; `/api/v1/admin/*` stays exactly as it was.

- **Dispatch**: paths equal to `/api/v1/admin` or starting with `/api/v1/admin/` go to
  `atomic_router_control::router(control)` unchanged (bearer on every request, 19 ops,
  admin JSON 404/405 envelopes). Everything else goes to the SPA router. No new API
  endpoint is added.
- **Served routes**: `GET /` and every other non-API `GET`/`HEAD` path (client routes:
  `/plugins/:id`, `/records/:id`, `/settings`, …) → embedded `index.html`,
  `Content-Type: text/html; charset=utf-8`, `Cache-Control: no-cache` (revalidate, so a
  rebuilt bundle is picked up immediately). Non-GET on a client route → JSON 405.
  `GET /assets/*` → embedded hashed asset with its content type (`text/javascript;
  charset=utf-8`, `text/css; charset=utf-8`, `image/svg+xml`, …) and
  `Cache-Control: public, max-age=31536000, immutable`; missing asset → JSON 404.
  `GET /favicon.svg` (and `/favicon.ico` when present) → embedded root file,
  `max-age=3600`. Static responses carry `X-Content-Type-Options: nosniff`.
- **JSON 404 stays JSON**: unknown `/api/...` paths (including `/api` and any
  `/api/v1/admin/*` path no route matches) return the admin envelope
  `{"error":{"code":"not_found","message":"not found"}}` with `application/json`; wrong
  method under `/api/...` → JSON 405 `method_not_allowed`. The SPA fallback never swallows
  them. `/api/v1/admin/*` unknown paths remain bearer-gated (401 without a token), as
  before.
- **Auth model**: static assets and `index.html` need no bearer token. The SPA is
  same-origin with the API (relative `/api/v1/admin/...` fetches, no CORS added). The
  Login screen probes `GET /plugins` with `Authorization: Bearer <token>`, stores the
  admin token in `localStorage` (`atomic-router.admin-token`), and sends it on every
  request. Any 401 clears the token and returns to Login. The login page shows where the
  token lives: `<managed_dir>/admin.token`, default `~/.atomic-router/admin.token`.
- **Security posture**: no cookie is used (no CSRF surface; `Authorization` is not sent
  cross-origin without CORS), but `localStorage` is readable by any script running on the
  admin origin — accepted for a loopback single-developer tool whose only scripts are the
  embedded bundle; no CSP in v1. The static assets hold no data. `/api/v1/admin/*` auth is
  unchanged and the UI performs no writes beyond the 19 admin ops.

**Refs.** D69, D79, D93, D115, D131; `crates/admin-ui/src/lib.rs`; `spec/security.md`;
`spec/data-shapes.md` §6; `spec/L3-flows/admin-ui.md`; `spec/L3-flows/mcp-admin.md`;
`docs/architecture.md`.

---

## D133 — Open-source license: Apache-2.0

The repository is licensed under the **Apache License, Version 2.0**: `LICENSE` at the repo
root, `license = "Apache-2.0"` in `[workspace.package]` (root `Cargo.toml`) inherited by
every workspace crate via `license.workspace = true`, and the license badge in `README.md`.
Not MIT, not dual.

**Why.** Apache-2.0 is permissive like MIT and adds an explicit patent grant and a
trademark clause — the right default for a tool with a wasm plugin ecosystem, third-party
provider connectors and corporate contributors. It is the dominant license among
agentic-era OSS of comparable scope (openai/codex, google-gemini/gemini-cli, block/goose,
cline, astral-sh/uv); MIT is common for smaller CLIs (opencode, badlogic/pi-mono,
astral-sh/ruff). Permissive either way; patent clarity and corporate contribution
friendliness decide it. Wasm plugin components are separate works invoked through the WIT
host boundary, not linked into the binary, so plugins carry their own license.

**Cost.** Longer license text and NOTICE obligations for redistributors; Apache-2.0 is
incompatible with GPLv2-only downstream (accepted for this audience).

**Refs.** `LICENSE`; `README.md`; `Cargo.toml`; `CONTRIBUTING.md`.

---

## D134 — Repository conventions: protected `main`, CI gate, squash-only, agent entry points

The launch conventions for the public repository (2026-12-24):

- **`main` is protected.** PR required (approvals not required, stale approvals dismissed),
  required status check `verify` from `.github/workflows/ci.yml`, conversation resolution
  required, linear history, force-pushes and deletions blocked, admins not enforced so
  automation can still push; head branches auto-delete on merge. Squash merges only
  (`allow_squash_merge=true`, merge commits and rebase off), update-branch allowed.
- **CI is the verification sequence.** `ci.yml` runs the `AGENTS.md` /
  `spec/implementation-plan.md` order on every push and PR — fmt, clippy, check, the six
  wasm builds, the four provider host-target unit-test lines, workspace tests, conformance —
  plus a Node step that builds the admin UI, typechecks it and fails if `ui/dist` is stale.
- **Release workflow.** `.github/workflows/release.yml` runs on `v*` tags (and
  `workflow_dispatch` as a build-only dry run): the five provider wasm components and
  Linux/macOS `atomic-router` binaries are attached to the GitHub release, so
  `github:aimlapi/atomic-router:<tag>:<asset>` installs resolve.
- **Contributor flow.** Conventional commits with the area as scope (`feat(ingress): …`);
  branch `type/<topic>`; `CONTRIBUTING.md`, issue forms (bug, feature, plugin),
  Discussions, labels, and a PR template checklist (tests, ADR, docs/spec truth, ledger,
  UI dist, no secrets); Dependabot weekly for cargo, npm (`ui/`) and GitHub Actions.
- **Agent entry points.** `AGENTS.md` (always-on rules, unchanged), `llms.txt`
  (llmstxt.org index of every doc), and `skills/` (also served over MCP). README is the
  front door and references `docs/assets/admin-ui.png`.

**Why.** A green, linear `main`; every change carries its decision and doc updates; humans
and agents enter through the same files. Mirrors the strongest agentic-era OSS repositories.

**Cost.** Every change goes through a PR and the full verification sequence (runner
minutes); admins can bypass in emergencies.

**Refs.** `.github/workflows/ci.yml`; `.github/workflows/release.yml`;
`.github/dependabot.yml`; `.github/ISSUE_TEMPLATE/`; `.github/PULL_REQUEST_TEMPLATE.md`;
`CONTRIBUTING.md`; `SECURITY.md`; `SUPPORT.md`; `CODE_OF_CONDUCT.md`; `llms.txt`;
`docs/assets/admin-ui.png`; `README.md`; `AGENTS.md`.

---

## D135 — MCP secret reveal gate, 0600 state files, MCP Host allowlist (issues #9, #10)

Security fixes for the any-key MCP plane and the local state directory (2026-12-24):

- **MCP `reveal=true` is gated.** `admin_settings_list {"reveal": true}` over the MCP plane
  returns plaintext secret values only when `[mcp] reveal_secrets = true` (default
  `false`) or the MCP request carries the admin bearer token (`Authorization: Bearer
  <token>` from `admin.token`, constant-time match). Otherwise the call is treated as
  `reveal=false` and secrets stay masked `"••••"` (unset stays `null`) — the `Setting`
  shape does not change. REST `GET /api/v1/admin/settings?reveal=true` is still gated by
  the admin bearer middleware and keeps returning plaintext. A wrong bearer does not unlock
  reveal. The check lives in `mcp` (`server.rs::mcp_reveal_allowed`), not in `control`:
  the admin op stays parity-identical, and only the MCP transport knows whether the
  request authenticated. Masking instead of 401/403 keeps agents working (they still get
  the full settings list) and the masked value is the existing one.
- **State files are operator-only (0600).** `store::Db::open` creates `router.sqlite3`
  `0600` before SQLite opens it and tightens the file plus existing `-wal`/`-shm` sidecars
  to `0600` on every open (a failed chmod on an existing file fails the open/boot rather
  than silently keeping it readable); boot calls `Db::tighten_state_permissions()` again
  after the first writes. Permissions are POSIX mode bits only (no encryption at rest).
  `admin.token` stays `0600`, and an existing token must now be at least 32 ASCII graphic
  characters (no whitespace) or boot fails naming the file. First-boot `config.toml` is
  written `0600` too (it can hold `[auth] data_tokens`, D136).
- **MCP Host allowlist derived from the listener.** rmcp's built-in `allowed_hosts`
  (loopback only) is replaced by a router middleware (`mcp::hosts::HostAllowlist`) applied
  to `/mcp`: loopback (`localhost`, `127.0.0.1`, `::1`) is always allowed; a specific
  `listen.mcp` bind IP is allowed; a wildcard bind (`0.0.0.0` / `::`) additionally accepts
  any IP-literal `Host` (so the host's LAN IP works without interface enumeration); a
  non-IP `listen.mcp` hostname and every `[mcp] allowed_hosts` entry (host or `host:port`,
  IPv6 bracketed) are allowed; anything else is 403 `Forbidden: Host header is not
  allowed`, missing Host is 400. The allowlist is logged at boot (`mcp Host allowlist`);
  the wildcard rule is shown as `<any-ip-literal>`.

**Why.** Anyone who could reach `/mcp` could read every provider key with one
unauthenticated call and the database holding the same keys was world-readable on a
shared host; binding MCP to a LAN address failed with a 403 that nothing documented.
`[mcp] reveal_secrets` is the explicit operator opt-in for LAN agents; the admin bearer is
the existing secret an operator already has. The Host policy keeps rmcp's DNS-rebinding
intent while making deliberate LAN binds work.

**Cost.** On a wildcard MCP bind any IP-literal `Host` is accepted (a DNS-rebinding page
can use an IP literal; the data plane has no Host check and MCP admin tools are any-key
anyway) — hostnames still need `[mcp] allowed_hosts`. Agents that relied on
unauthenticated `reveal=true` now get `"••••"` until the bearer is sent or the operator
sets `[mcp] reveal_secrets = true`. `-wal`/`-shm` tightening inherits the process umask
between creation and the chmod inside `Db::open` (the DB is opened before the listeners
bind).

**Refs.** `crates/mcp/src/{hosts.rs,lib.rs,server.rs}`; `crates/control/src/{auth.rs,settings.rs}`;
`crates/store/src/db.rs`; `crates/config/src/schema.rs`; `config/default.toml`;
`crates/atomic-router/src/lib.rs`; `spec/security.md`; `spec/data-shapes.md` §2, §6, §7;
`SECURITY.md`; `skills/atomic-router/SKILL.md`; tests `p8_security_ops.rs`,
`p8_mcp_reveal_*`, `p8_mcp_host_*`, `p8_state_db_*`.

---

## D136 — Self-hosting ops hardening (issue #16)

The bounded, high-value subset of the self-hosting checklist; the rest is listed under
**Deferred**. Every addition is default-off or default-unchanged except the health routes,
audit log lines and the warning on non-loopback binds.

- **Status endpoints.** `GET /healthz` → `200 {"status":"ok"}` and `GET /readyz` → `200
  {"status":"ready"}` / `503 {"status":"not_ready"}` (database answers `PRAGMA
  user_version`) on all three listeners, without auth, as explicit routes before the admin
  SPA fallback. `GET /metrics` on the admin listener (no auth) returns Prometheus text
  `0.0.4` with aggregate counters only: `atomic_router_uptime_seconds`,
  `atomic_router_requests_total{kind}`, `atomic_router_request_errors_total`,
  `atomic_router_cost_usd_total`, `atomic_router_plugins`, `atomic_router_entries`
  (new `store::Db::request_metrics`). No secrets. Auth stays off these paths: they are
  liveness/scrape surfaces; the admin listener's `/api/v1/admin/*` bearer check is
  unchanged.
- **Admin token lifecycle.** Comparison is constant-time (`shared::auth::constant_time_eq`);
  a token must be at least 32 ASCII graphic characters (`MIN_ADMIN_TOKEN_LEN`, boot
  validation); the auth middleware re-reads `<managed_dir>/admin.token` on each request
  (falling back to the boot token with a WARN if the file is unreadable/invalid) so
  `atomic-router rotate-admin-token` — a new clap subcommand with the global `--config` —
  rewrites the file atomically (`admin.token.tmp` → rename, mode `0600`, 32 random bytes
  hex, preserving an existing file's owner/group) and the old token stops working
  immediately, without a restart. First-boot `config.toml` is written `0600` (it can hold
  `[auth] data_tokens`).
- **Audit log.** `#[admin_op]` emits one INFO `admin op` line per call with `op` (the MCP
  tool name), `surface` (`rest` | `mcp`), `ok`, and on failure `error_code`
  (including argument-extraction failures); admin REST bearer rejections log an INFO
  `admin auth rejected` line. Request bodies, arguments and secrets are not logged. Admin
  ops still do not create `requests` rows (D68).
- **Local plugin install is a client error when the file is bad.** For a `/abs/file.wasm`
  source, an unreadable/missing file, a file over `max_plugin_bytes`, or a describe
  failure (not a component, trap, timeout) is `400 invalid_request` with
  `details.field = "source"` instead of `502 install_failed`. GitHub fetch/describe
  failures and hook failures stay `502 install_failed` with `details.stage`. A failed
  fresh install removes the whole `plugins/<slug>/` directory it created (not only
  `data/`), the module file and any catalog rows; an update failure still restores the
  previous record, module and catalog and keeps the data directory. Incompatible installs
  keep their record, `module.wasm` and (on an update) the existing data directory as
  before.
- **Alias charset.** `admin_aliases_set` accepts 1..=100 characters of
  `[A-Za-z0-9._:-]` (no `/`, whitespace or control characters); anything else is `400
  invalid_request`, `details.field = "alias"`. An accepted alias always round-trips
  through `/api/v1/admin/aliases/{alias}` and routes as a model name.
- **Opt-in data-plane hardening (config-gated, defaults unchanged).** `[auth]
  data_tokens = []`: when non-empty, data-plane requests (except `/healthz`, `/readyz`)
  must carry `Authorization: Bearer <token>` or `x-api-key: <token>` matching one entry
  (constant-time, entries ≥ 8 ASCII graphic chars); missing/wrong → `401 unauthorized` in
  the OpenAI envelope with `X-Request-Id`. `[limits] rate_limit_rpm = 0`: when > 0, a
  fixed 60-second window per presented token (`"anonymous"` for every request when
  `[auth] data_tokens` is empty, so a client-supplied key cannot mint buckets) allows that
  many requests; excess → `429` with code `overloaded`, `details.limit =
  "rate_limit_rpm"`, `X-Request-Id` (the closed error set is unchanged; the `overloaded`
  kind carries status 429 for this case). `[cors] allowed_origins = []`: when non-empty,
  `"*"` or exact `scheme://host[:port]` origins get `Access-Control-Allow-Origin` +
  `Vary: Origin` on responses, and `OPTIONS` is answered `204` with allow-methods/headers
  before auth (preflights carry no token); with the default empty list there are no CORS
  headers and `OPTIONS` stays 405 on a known path. `/healthz` and `/readyz` bypass auth,
  rate limiting and CORS.
- **Exposure warning.** Every listener bound to a non-loopback address (including
  wildcard) logs a WARN naming the listener and that plane's exposure (data any-key
  unless `data_tokens`; MCP any-key with admin tools; admin REST bearer-gated but
  health/metrics/UI unauthenticated).
- **Packaging.** `docs/self-hosting.md` carries example systemd unit and Dockerfile (with
  `/data` owned by the service user and an explicit `0.0.0.0` container config) plus
  backup (`sqlite3 .backup`, `0700` directory, `0600` files), token rotation (run as the
  service user), metrics/scrape and reverse-proxy notes.

**Deferred.** TLS termination and certificate handling (use a reverse proxy); a stored
`api_keys` table (tokens live in the boot config only); multi-process or persistent rate
limits (the limiter is in-memory per process, fixed window, no `Retry-After`); CORS
credentials/cookies; per-origin method lists; admin UI controls for tokens/tokens
config; first-class launchd plist.

**Why.** A self-hosted deployment needs liveness/scrape endpoints that are not the SPA
fallback, a rotatable admin secret, a log of who called what, 4xx for client-caused
install errors, and a way to put a shared box behind token auth without changing the
zero-setup loopback default (D15). Keeping every new knob off by default preserves the
existing contract and tests.

**Cost.** The admin listener's `/metrics` is unauthenticated (aggregate counts only; bind
it to loopback or a trusted network); the auth middleware stats `admin.token` per admin
request (one tiny file read; fine for a local tool); a live-reloaded token means deleting
the file falls back to the boot token until restart.

**Refs.** `crates/atomic-router/src/{lib.rs,main.rs}`; `crates/control/src/{auth.rs,ops.rs,aliases.rs,plugins.rs}`;
`crates/control-macros/src/lib.rs`; `crates/store/src/records.rs`; `crates/ingress/src/{lib.rs,routes.rs,security.rs}`;
`crates/mcp/src/lib.rs`; `crates/admin-ui/src/lib.rs`; `crates/shared/src/auth.rs`;
`crates/config/src/schema.rs`; `config/default.toml`; `docs/self-hosting.md`;
`spec/security.md`; `spec/data-shapes.md`; tests `p8_security_ops.rs`.

---

## D137 — MCP tool and skill name resolution (short names and URIs)

*2026-12-24*

**Decision.** `tools/call` keeps the registered `mcp_name` canonical and adds resolution:
1. exact registered `mcp_name` (or its `naming::normalize_mcp_name` form, case/separator
   tolerant — unique in the catalog);
2. else the declared plugin-local `manifest.name`, normalized the same way, when exactly
   one installed catalog entry has it (`hirebase_estimate`, `monid_run`, `arxiv_search`);
3. an ambiguous declared name → JSON-RPC `-32602` listing every candidate registered name
   (message `` ambiguous tool `x`: matches a, b; use the registered name ``, data
   `candidates`);
4. no match → the existing lazy-refresh-and-retry once path, then `-32602` `unknown tool:
   <name>` with the closest registered names (`did you mean: …`, data `candidates`), or a
   `search_tool`/`tools/list` hint when none is close. Exact registered names behave as
   before. `tools/list`, `search_tool`, and the chat `tools` merge still expose the
   registered name only.

Skills: `skills/get` and `resources/read` resolve the canonical
`skill://<owner>/<skill>/<path>` (owner = `router` or plugin slug) first, then the short
`skill://<skill>/<path>` when exactly one owner has that skill name (for example
`skill://jobs/SKILL.md`). `resources/read` returns the canonical content URI for a short
read; `skills/get` rebinds the returned skill's URI (and file resource URIs) to the
requested URI because rmcp requires `result.skill.uri == request.uri`. Ambiguous short
skill URI → `-32602` listing candidate canonical URIs; unknown skill URI → an error whose
message suggests available canonical `SKILL.md` URIs; `resources/read` on a missing path
inside a known skill suggests that skill's files (a non-`SKILL.md` path on `skills/get`
suggests the skill's `SKILL.md` URI).

The bundled `atomic-router` skill documents the registered-name and slug rules
(`local_<stem>__<name>`, `<org>_<repo>__<asset>__<name>`, normalization and 64-char hash
truncation, skill owner `local_<stem>`/`github_<org>_<repo>__<asset>`); the provider skills
keep using their declared short names, which now work verbatim on a fresh local install.
`spec/provider-contract.md`, `spec/data-shapes.md` §6/§7, `spec/L3-flows/mcp-skills.md`,
`docs/architecture.md` and the MCP `instructions` state both forms.

**Why.** Issue #11: two tryout personas hit `unknown tool: hirebase_estimate` /
`unknown tool: arxiv_search` and `-32002` for `skill://hirebase/jobs/SKILL.md` after a
local install, because registered names carry the plugin prefix (`local_<wasm-stem>__`) and
skill owners are slugs. Short names are what plugin authors and bundled skills naturally
write; resolving an unambiguous short name keeps the registry prefix authoritative while
making both forms work. Suggesting candidates turns a dead end into one corrected call.

**Cost.** A short declared name is ambiguous when two plugins declare it — the error lists
candidates and the registered name is required; the exact-name fast path stays indexed and
the catalog is scanned only for a declared short name or a miss (small rows); error
messages gain candidate text; `skills/get` changes the returned short
URI rather than canonicalizing it. No schema or database change.

**Refs.** Issue #11; `crates/catalog/src/lib.rs` (`ToolResolution`, `Catalog::resolve_tool`);
`crates/mcp/src/server.rs`; `crates/mcp/src/skills.rs`; `skills/atomic-router/SKILL.md`;
`spec/provider-contract.md`; `spec/data-shapes.md` §6, §7; `spec/L3-flows/mcp-skills.md`;
`spec/L3-flows/mcp-tool-call.md`;
`crates/atomic-router/tests/p4_mcp_admin.rs` (`p4_mcp_short_tool_names_and_skill_uris_resolve`);
`crates/provider-hirebase/src/lib.rs`, `crates/provider-monid/src/lib.rs` skill schema tests.

---

## D138 — Opaque-tool authoring example, name rule and conformance verdict

*2026-12-24*

**Decision.** `skills/add-a-plugin/SKILL.md` and `spec/provider-contract.md` now show a
complete opaque-tool call: manifest entry with a required `message` field, MCP `tools/call`
arguments, the exact `atomic-router.opaque.request/v1` bytes (`arguments` object inserted
verbatim), the `atomic-router.opaque.response/v1` bytes with `content`, `is_error` and
`measures.calls = 1`, the mapping to MCP `content`/`isError`, argument validation (the
router does not validate against `input_schema`; the guest returns 400/422
`provider-error` or `is_error: true`), and the registered-name rule from D137.

The conformance kit's `opaque_tool_call` check synthesizes a valid arguments object from
the first tool entry's `input_schema` required fields (simple JSON Schema types, enums,
min/max, arrays, objects, `anyOf`/`oneOf` required branches). When the schema has required
fields it also sends `{}`: a 400/422 `provider-error` or an `is_error: true` response is
reported as `correctly rejected invalid input (...)`; accepting `{}` is noted; a 5xx/other
error on the invalid probe is a failure. The valid-arguments call must return a valid
opaque envelope with `is_error: false`; `FAIL opaque_tool_call` now means that call failed
or the plugin rejected empty arguments with a non-4xx error when no valid arguments could
be synthesized. Unit tests cover the argument synthesizer.

**Why.** Issue #13: a new plugin author guessed the opaque payload shape wrong (first live
call failed `"keywords field (string) required"`), had to read SQLite to learn the
`local_...__` registered name, and saw `FAIL opaque_tool_call` when their plugin correctly
rejected the kit's empty arguments.

**Cost.** The synthesizer handles simple required fields only; an unsupported required
schema falls back to the `{}` probe and reports the rejection as expected rather than
proving the valid path; only the first tool entry is probed.

**Refs.** Issue #13; `skills/add-a-plugin/SKILL.md`; `spec/provider-contract.md`;
`spec/implementation-plan.md` (conformance kit); `crates/conformance/src/matrix.rs` (including
`sample_arguments_derives_required_values` and `invalid_input_verdict_classifies_rejections`).

---

## D139 — Hirebase `usage` tool, self-describing estimate and `jobs` skill accuracy

*2026-12-24*

**Decision.** The Hirebase provider (`crates/provider-hirebase`) gains its fifteenth tool,
`hirebase_usage` (`GET /v2/billing/usage/summary`, free, `measures.usd = 0`), returning the
account's per-meter `used` / `included` / `remaining` (jobs, companies, insights, salary
benchmarks, resume embeds), billing source, plan keys and period; verified live against the
API and OpenAPI 2.0.0 (`UsageSummaryOut`). `hirebase_estimate` now returns a
self-describing object keeping upstream `cost` plus `would_bill` (jobs, not dollars),
`usd` (`would_bill × $0.005`), `limit` (sent value or 10), `matching_jobs` (total when
known — `limit: 0` or `cost < limit` — else `null`) and `note`; its description says what
it returns and the 20-estimates/24h Free limit.

The bundled `jobs` skill is corrected to the live payload: `_id`, `job_title`,
`company_name`, `location_raw`, `location_type`, `salary_range` (usually null), `_id` and
`application_link`; `location_types` is work arrangement and `geo_locations.country` is
geography (Berlin remote example: `{"location_types":["Remote"],"geo_locations":
[{"country":"Germany"}]}`); `hirebase_estimate` / `hirebase_usage` semantics; one Free-plan
source of truth in `docs/keys-needed.md` (lifetime 1,000 jobs / 100 companies / 25 insights
/ 5 salary benchmarks / 0 resume embeds; 20 estimates per 24h) referenced by the skill and
used in tool descriptions; explicit privacy/consent note before `hirebase_embed_resume`
saves the CV at Hirebase; save-large-output-to-disk guidance. A provider unit test checks
every backticked `hirebase_*` tool and every backticked snake_case field in `SKILL.md`
against the descriptor's entry names and input/output schema keys.

**Why.** Issue #14: the skill named fields that do not exist, returned US jobs for a naive
remote search, left `{"cost":242}` unexplained, had conflicting Free numbers and no
remaining-allowance tool, and lacked privacy/save-to-disk guidance. The usage endpoint is
free and returns exact allowances, so an agent can check before spending.

**Cost.** `hirebase_estimate` wraps the upstream body instead of passing it through (the raw
`cost` is kept; future upstream fields beyond `cost` are not forwarded); `hirebase_usage`
adds one more manifest entry and tool description to the merged catalog; the Free-plan
table in `docs/keys-needed.md` is a snapshot verified 2026-12-24 and `hirebase_usage` is the
live truth if Hirebase changes plans.

**Refs.** Issue #14; `crates/provider-hirebase/src/{lib,tools}.rs`;
`crates/provider-hirebase/SKILL.md`; `docs/keys-needed.md`; `docs/vision.md`;
`docs/architecture.md`; `spec/glossary.md`; `spec/L4-tech.md`;
`spec/implementation-plan.md`; `README.md`.

---

## D140 — Catalog tool merge modes (`[tools] merge`) and record prompt breakdown (issue #12, supersedes D88's unconditional merge)

*2026-12-24*

**Decision.** The D88 catalog tool merge becomes configurable under a new boot-config section:

```toml
[tools]
merge = "all"   # "all" (default, D88 behavior) | "matching" | "off"
```

- `all` (default, backward compatible): every catalog entry whose `mcp_name` is not already
  client-declared is merged into the chat `tools` array, in `mcp_name` ascending order, no cap
  (unchanged D88).
- `matching`: only entries relevant to the request merge. An entry matches when one of its
  keywords — any manifest `tag`, or a word of its plugin-local manifest `name`, at least 2
  characters — equals a case-insensitive alphanumeric word of the client request text
  (`messages` string values, including text blocks, tool-call arguments and tool results;
  the injected router instruction and non-message fields such as `model` are excluded) or
  that word plus a simple plural `s` (`image` matches `images`). Client-declared tools are
  unchanged and still shadow a same-name catalog entry.
- `off`: no catalog entry is added; a request with no client tools sends no `tools` field.

The mode applies to all three chat wire formats and every tool-loop round (the merge runs
once in `ingress::prepare` on the normalized request the rounds reuse); tool resolution
stays on for names the model sees. Config validation rejects any value outside
`all|matching|off` naming `tools.merge`.

**Prompt breakdown.** Every chat request record now stores an estimated prompt-token
breakdown (new SQLite migration `0002_prompt_breakdown.sql`: `requests.prompt_tokens_router`,
`prompt_tokens_merged_tools`, `prompt_tokens_client`, all nullable for non-chat rows).
`admin_records_get` and `admin_records_list` expose it as
`prompt_breakdown: {router_prompt, merged_tools, client}` (null when not recorded):
`router_prompt` = the injected first system message when `inject_system_prompt` actually
inserted it (0 when disabled or already present), `merged_tools` = the catalog-added tool
objects, `client` = the decoded normalized request before the router's additions (client
messages and client-declared tools). Each value is `ceil(serialized JSON chars / 4)` — a
size heuristic, **not** an upstream tokenizer count — so the sum approximates the prompt
size attributable to each part. The admin UI record detail shows the three fields plus
their total; CSV export includes the three raw columns.

**Why.** Issue #12 measured the D88 merge as ~18.4 KB of JSON / ~5,441 prompt tokens on
every chat request with fal installed (10 entries: 8 fal media + the test plugin's 2), 2,188
prompt tokens with aimlapi+openrouter installed on a "Say hi" (`max_tokens: 16`), and 77
prompt tokens with only openrouter installed (no entries) — overhead proportional to the
installed catalog, invisible in records. `all` stays the default so no existing install
changes silently; `matching` and `off` let an operator trade tool discoverability for
overhead; the breakdown attributes `tokens_in` to router vs client material.

**Cost.** `matching` can miss an entry whose tags/name do not appear in the request text
(e.g. a vague request); operators can keep `all` or widen plugin tags. The breakdown adds
three nullable columns and three integers per chat record; estimates can differ from the
upstream tokenizer by a factor of roughly ±20%.

**Refs.** Issue #12; D88, D129; `spec/data-shapes.md` §§1, 2, 6, 8, 9;
`spec/L3-flows/llm-chat-request.md`; `spec/L3-flows/tool-resolution.md`;
`spec/glossary.md`; `docs/architecture.md`; `README.md`; `config/default.toml`;
`crates/config/src/schema.rs`; `crates/translation/src/{tools,prompt}.rs`;
`crates/catalog/src/lib.rs`; `crates/ingress/src/tool_loop.rs`;
`crates/store/migrations/0002_prompt_breakdown.sql`; `crates/store/src/{rows,records}.rs`;
`crates/telemetry/src/writer.rs`; `crates/control/src/records.rs`; `ui/src/pages/RecordDetail.tsx`.

**Tests.** Config unit tests (`tools.merge` default/all/matching/off/bad value/type);
translation unit tests (off adds none and keeps client tools, matching selects name/tag words
with plurals, request text excludes non-message fields, token estimate);
`crates/atomic-router/tests/p9_cost_prompt.rs` (merge=off "Say hi" sends no `tools` field
and a small payload with `prompt_breakdown.merged_tools = 0`; matching selects image/echo
by tag and plural, shadows same-name client tools; default `all` still merges both entries
and reports a positive breakdown; record detail and list expose the fields).

---

## D141 — Spend budget, `/v1/models` pricing and aliases, record filters/counts/CSV, multi-key semantics (issue #15)

*2026-12-24*

**Decision.**

- **Spend cap.** `[limits] budget_usd = 0.0` (0 = unlimited) and `[limits] budget_period =
  "month"` (`"day"` | `"month"` in UTC calendar boundaries, or `"total"` over all retained
  records) cap data-plane spend. Before dispatching any billable data-plane route (chat,
  embeddings, audio, decisions, realtime; never `/v1/models`, `/healthz`, `/readyz`),
  `ingress` sums `requests.cost_usd` with `started_at >= window_start` (SQLite
  `SUM`). When `spent >= budget_usd` it returns HTTP 429 with the new closed error kind
  `budget_exceeded` (code/type `budget_exceeded`, status 429; Anthropic envelope maps 429
  to `rate_limit_error`; decisions envelope `budget_exceeded`) before any upstream call, and
  records the rejection as an error request row (`http_status = 429`, `error_code =
  budget_exceeded`, 0 attempts). Checked against recorded completed spend, so concurrent
  in-flight requests can overshoot by at most their cost. The admin records list response
  carries `budget: {budget_usd, period, spent_usd, remaining_usd|null}` and `/metrics`
  exposes `atomic_router_budget_usd`, `atomic_router_budget_spent_usd` and (when a cap is
  set) `atomic_router_budget_remaining_usd` labelled `budget_period`. Budget 0 leaves the
  old unlimited behavior. Configuration validation rejects negative/non-finite
  `budget_usd` and periods outside `day|month|total`.
- **`/v1/models` includes.** `GET /v1/models?include=pricing,aliases` (comma-separated,
  order free; URL-encoded comma works) keeps the default shape untouched and adds:
  - `pricing` (with `pricing`): the effective price of the cheapest standardized-surface
    fallback target for the canonical name (`sort_price`, then `plugin_key`, `surface`,
    `declared_name`): `{currency, input_per_million, output_per_million,
    cached_input_per_million, rules, source: "plugin"|"operator", surface}`; absent token
    rules are `null`, `rules` carries the full effective rate rules.
  - `aliases` (with `aliases`): the sorted alias names whose target is that canonical name
    (`[]` when none). Both OpenAI and Anthropic shapes get the fields. Unknown `include`
    values → 400 `invalid_request` (`details.field = "include"`).
- **Records filters, counts, CSV.** `admin_records_list` accepts `alias?` (records whose
  requested `model` equals the alias name) and `plugin?` (records with at least one attempt
  whose `plugin_id` equals the value) next to `model/kind/status/limit/before`. Its JSON
  response becomes `{items, counts, budget}`: `counts` summarizes all rows matching the
  filters (ignoring `limit`/`before`): `{requests, tokens_in, tokens_out, cached_tokens_in,
  cost_usd, by_model[{model, requests, cost_usd}], by_alias[{alias, requests,
  cost_usd}] (only models that are alias keys), by_plugin[{plugin_id, requests,
  cost_usd}] (distinct requests and summed attempt cost per plugin)}`. REST
  `GET /api/v1/admin/records?format=csv` (or `Accept: text/csv`; `format=json` overrides
  Accept) returns the same filtered/paginated rows as RFC 4180 CSV with header `id,
  started_at, finished_at, kind, wire_format, model, status, http_status, latency_ms,
  tokens_in, tokens_out, cached_tokens_in, cost_usd, error_code, error_message, attempts,
  tool_rounds, prompt_tokens_router, prompt_tokens_merged_tools, prompt_tokens_client`,
  `Content-Type: text/csv; charset=utf-8` and an attachment disposition; bad `format` → 400
  `invalid_request` (`details.field = "format"`). CSV is REST only (the MCP
  `admin_records_list` stays JSON); the admin UI adds Alias/Plugin filters, an Export CSV
  button and budget/counts display.
- **Multi-key / key replacement semantics (documented, no multi-key implementation).** A
  plugin instance is keyed by source identity: `github:<org>/<repo>:<asset>` or
  `local:<wasm-file-stem>`. Installing the same key again updates the module/catalog in
  place (data directory and previous settings are kept) and the install `settings` map
  overwrites only the named settings — a second `api_key` replaces the first; there is no
  per-key rotation or per-request key selection. Two keys for one provider work by
  installing the same wasm under two distinct local file names (`local:<stem-a>` and
  `local:<stem-b>`): two plugin instances, two model/entry rows; same-name models join the
  price-sorted fallback chain, and `request_attempts.plugin_id` shows which instance (and
  key) served each call.

**Why.** Issue #15 (cost-focused persona): `/v1/models` had `pricing: null` for every model
while prices lived only behind the admin token; aliases were invisible; there was no cap
("could spend $1000 in an hour"), no per-model/alias/plugin counts or CSV export, and a
second key silently replaced the first. `/v1/models?include=pricing` keeps public clients
price-aware without changing the default shape asserted by existing tests; `include` layering
keeps `/v1/models` shape-stable. The budget cap reuses `requests.cost_usd` (already computed
by telemetry) and returns a dedicated error kind so clients can distinguish a cap from a
provider 429; budget `total` matches the retention window (older records pruned by
`retention_days` no longer count).

**Cost.** Budget queries add one indexed `SUM` per billable request (`requests_started_at`
index). Counts add aggregate queries per records list (`GROUP BY model`, alias join, plugin
subquery over attempts). `/v1/models?include=pricing` reads all model rows and recomputes the
cheapest target per name per request (small catalog). Rejections are recorded as extra 0-
attempt error rows.

**Refs.** Issue #15; D16, D62, D63, D67, D72, D88, D140; `spec/data-shapes.md` §§1, 2, 3, 4,
5, 6, 8, 9; `spec/glossary.md`; `docs/architecture.md`; `README.md`;
`docs/self-hosting.md`; `crates/shared/src/{error,budget}.rs`;
`crates/config/src/schema.rs`; `crates/store/src/records.rs`;
`crates/telemetry/src/{writer,prune}.rs`; `crates/ingress/src/{routes,models,lib}.rs`;
`crates/catalog/src/lib.rs`; `crates/control/src/{records,ops,router,lib}.rs`;
`crates/atomic-router/src/lib.rs`; `ui/src/**`.

**Tests.** Shared budget unit tests (period parsing, UTC day/month/leap-year/pre-epoch
boundaries, total); config unit tests (budget defaults, integer/float, negative/NaN, period
validation); `/v1/models` include parsing and per-million unit tests; integration
`crates/atomic-router/tests/p9_cost_prompt.rs` (spend cap: first call 200, second 429
`budget_exceeded` with no upstream call and a recorded 0-attempt 429 record, Anthropic mapped
envelope, `/v1/models` unblocked, admin budget status + `/metrics` gauges, budget 0
unlimited; `/v1/models` pricing input/output per million, null absent rules, aliases list,
combined include in Anthropic shape, default shape unchanged, bad include 400; records
alias/plugin filters, counts totals/groups, CSV via format and Accept, CSV escaping, format
override/validation, CSV bearer auth). Existing `/v1/models` and records tests still pass
unchanged.

---

## D142 — EGM review fixes for D140/D141: pending-spend budget accounting, unpaginated CSV, semantic matching text, pricing tie-break

*2026-12-24*

**Decision.** Follow-up fixes from the EGM review of D140/D141, no scope change:

- **Budget race.** `Telemetry` tracks the micro-USD cost of records queued for the async
  writer but not yet committed (`pending_micros`, added in `record()`, released after the
  writer's `insert_request` or on a dropped queue; `pending_cost_usd()` /
  `pending_spend_micros()`). `ingress`'s budget check adds it to `spent_since`, and
  `control::budget_status` (`/metrics`, records `budget`) adds the shared counter, so a
  sequential request cannot slip past the cap while the writer is behind. Pending spend is
  added to the current window's persisted sum (a record queued across a day/month boundary
  counts in the new window); concurrent in-flight requests remain unreserved.
- **CSV export is not page-truncated.** REST CSV ignores `limit`/`before` pagination and
  exports every matching row, capped at 10,000 (ordered `started_at DESC, id DESC`); the
  store's `list_records` clamp becomes 1..=10_000 (the JSON admin list still clamps to
  500). UI Export CSV sends no page limit. CSV uses CRLF row endings (RFC 4180) and prefixes
  a field starting with `=`, `+`, `-` or `@` with `'` (formula-injection guard on
  provider-controlled `error_message`).
- **`matching` haystack is semantic.** `request_text` collects only message text
  (`content`, `text`, `result`, `name`) and tool-call `arguments`/`input` strings; structural
  keys (`role`, `type`, `id`, `tool_call_id`, `media_type`, URLs) are skipped, so an
  Anthropic/OpenAI image content block no longer matches an `image`-tagged entry by itself.
- **Pricing target matches routing's comparator.** `Catalog::public_models` carries
  `plugin_id` and orders `sort_price`, `plugin_id`, `declared_name` (then `surface`,
  `plugin_key`), matching `routing.plan`'s tie-break; the cheapest standardized-surface
  target across surfaces remains the advertised row, now documented.
- **Docs.** `spec/data-shapes.md` validation list, `/v1/models` include shapes, list-wrapper
  exception and CSV semantics; README/architecture measured-overhead wording ("fal + test
  plugin, 10 entries"); implementation-plan dependency note; flow notes.

**Why.** EGM review findings: [P1] budget race against the async telemetry writer (and a
timing-dependent budget test); [P2] CSV silently truncated to one page; [P3] structural
strings in the matching haystack; [P3] pricing tie-break diverging from routing; doc gaps
and CSV formula/CRLF nits.

**Cost.** One atomic counter per record and compare-exchange on writer release; CSV cap
bounds export memory; semantic text extraction is slightly narrower (URLs/media types no
longer trigger matches); pending spend can over-count the current window by queued records
from the previous boundary until the writer commits.

**Refs.** D140, D141; `crates/telemetry/src/writer.rs`; `crates/ingress/src/routes.rs`;
`crates/control/src/{ops,lib,records}.rs`; `crates/store/src/records.rs`;
`crates/translation/src/prompt.rs`; `crates/catalog/src/lib.rs`;
`crates/atomic-router/src/lib.rs`; `ui/src/pages/Records.tsx`; `spec/data-shapes.md`;
`spec/L3-flows/{catalog-discovery,admin-ui,mcp-admin}.md`; `README.md`;
`docs/architecture.md`; `docs/vision.md`; `spec/implementation-plan.md`.

**Tests.** Telemetry unit test `cost_micros_handles_edges`; translation unit test
`request_text_skips_structural_strings_and_keeps_tool_arguments`; integration p9: budget
enforcement without waiting for the writer, matching ignores an Anthropic image block,
pricing tie-break picks the routing-first plugin (`local:pa` rates), CSV ignores `limit=1`
and emits CRLF, formula guard on `=oops, "quoted"`.

---

## D143 — Wire-format validation, media search prices, `/v1/images/generations`, media output persistence (issues #18, #17)

*2026-12-24*

**Decision.**

- **Local required-field validation (issue #18).** `translation::decode_chat_request`
  checks each chat wire format's obvious required fields before Switchyard decoding,
  conservatively (presence/type only): `/v1/chat/completions` requires a non-empty
  `messages` array; `/v1/responses` requires `input` as a non-empty string or non-empty
  array — when `input` is missing and `messages` is present → 400 `invalid_request`
  `` `input` is required for /v1/responses (did you mean /v1/chat/completions?) ``
  (`details.field = "input"`); `/v1/messages` requires a non-empty `messages` array and
  `max_tokens`. Unknown top-level fields still survive in `extensions` (D88, D103); valid
  bodies decode unchanged. Translation tests cover `/v1/responses` with `input` as a string
  and as an array.
- **Prices in catalog search (issue #17).** `SearchItem`/`SearchRow` gain `price` (the
  effective `Price`) and `sort_price`; the FTS query selects `entries.price` and
  `entries.sort_price`; MCP `search_tool` results and admin `admin_tools_search` both
  return `{name, description, plugin_id, score, price, sort_price}`; the admin UI search
  result shows the sort price.
- **`POST /v1/images/generations` (issue #17).** OpenAI Images request
  `{"model","prompt","n"?,"size"?,"response_format"?}` mapped onto a catalog `media` entry
  (`image_generate` on fal/aimlapi). `model` resolves like `tools/call` (D137: registered
  `mcp_name`, else a unique declared entry name; one lazy refresh on a miss) and must be a
  `media` entry; unknown → 404 `unknown_model`, a tool entry / ambiguity / bad field → 400
  `invalid_request`. The entry's `input_schema` decides the mapping names: `prompt` →
  `prompt`; `n` → `n` when the schema declares `n`, else `num_images` when it declares
  `num_images`, else `n` (bounded by the property's schema `maximum` when present, else
  10 for `n` / 4 for `num_images`); `size` (`<width>x<height>`, each 1..14142) →
  `image_size: {width, height}`;
  `response_format` only `"url"`. The entry runs on the media invoke path (`surface =
  media`, `entry = manifest.name`, `media_ms`, opaque request/response envelopes, one
  attempt row kind `media`, cost from the entry's effective price) and returns
  `{"created": <unix seconds>, "data": [{"url": ...}]}`. Opaque `is_error` → 502
  `provider_error` with the entry's code/message; no image URL → 502 `chain_exhausted`.
  New `RequestKind::Image` (`"image"`) and `WireFormat::OpenaiImages` (`"openai_images"`);
  the route is billable for the spend budget (D141).
- **Media output on records (issue #17).** Migration `0003_media_output.sql` adds
  `requests.media_output TEXT`: a JSON array of `{url, kind, content_type?, width?,
  height?}` extracted by `shared::media` from opaque content blocks (JSON text
  `images[].url`, `image`/`video`/`audio`.url, `data[].url`, `files[].url`; image blocks as
  `data:` URIs), deduplicated, at most 8 items, URLs ≤ 2,048 chars for persistence. It is
  written only when the invoked catalog entry is kind `media` (MCP `tools/call` on a media
  entry, `/v1/images/generations`, media entries invoked by the chat tool loop; non-media
  tool records stay `null`); `record_json` (`admin_records_get`/`admin_records_list`)
  returns `media_output`, and the admin UI record detail previews images/video/audio and
  links the URL. Prompts and other response content are still not stored; CSV columns are
  unchanged (no `media_output`).
- **Docs.** README: "Media and creative" (8 fal entries + prices, the images endpoint,
  `media_output`), MCP `Accept: application/json, text/event-stream` requirement (missing →
  HTTP 406 `Not Acceptable: Client must accept both application/json and text/event-stream`),
  and one curl example per chat wire format; `skills/atomic-router/SKILL.md` the same;
  `docs/keys-needed.md` fal row (`FAL_KEY`/`api_key`, header `Authorization: Key <key>`);
  `spec/data-shapes.md` §1/§5/§6/§7/§8; `spec/L3-flows/llm-chat-request.md`,
  `standardized-surfaces.md` and the new `media-images.md`; glossary; architecture.

**Why.** A chat-shaped body sent to `/v1/responses` failed upstream with an opaque 400
(`Input must have at least 1 token.`) and the endpoint had no request example (issue #18).
Agents could not compare media prices over MCP, had no OpenAI-style images path, and the
returned media URL was lost after the call (issue #17).

**Cost.** A body missing a wire format's required field now gets a local 400 instead of
the provider's error; `/v1/images/generations` supports only media entries and
`response_format=url` (no `b64_json`, no fallback chain across entries); `media_output`
keeps URLs/metadata, not bytes, and drops data URIs longer than 2,048 chars from records;
records now store media URL metadata (privacy wording updated); the images route is a
single-entry invoke, not a routing plan.

**Refs.** `crates/translation/src/chat.rs`; `crates/store/src/{rows,catalog,records,db}.rs`;
`crates/store/migrations/0003_media_output.sql`; `crates/catalog/src/{lib,search}.rs`;
`crates/shared/src/{media,surface}.rs`; `crates/ingress/src/{images,routes,tool_loop,lib}.rs`;
`crates/mcp/src/{server,tools}.rs`; `crates/control/src/{records,tools}.rs`;
`crates/telemetry/src/writer.rs`; `ui/src/{lib/types.ts,pages/RecordDetail.tsx,pages/Tools.tsx}`;
`README.md`; `skills/atomic-router/SKILL.md`; `docs/keys-needed.md`; `spec/data-shapes.md`;
`spec/L3-flows/{llm-chat-request,standardized-surfaces,media-images}.md`;
`spec/glossary.md`; `docs/architecture.md`.

**Tests.** Translation unit tests `responses_input_accepts_string_and_array`,
`chat_shaped_body_to_responses_is_local_invalid_request`,
`required_fields_are_validated_for_chat_and_anthropic`; shared media extraction tests;
ingress images unit tests; integration `p10_wire_media` (chat-shaped `/v1/responses`,
`/v1/messages` `max_tokens`, images happy path, mapping payload, record `media_output`,
admin record detail, validation/failure paths, chat tool-loop media entry records
`media_output`); `p4_mcp_admin` (search prices, media record `media_output`, non-media tool
stays `null`); `p0_boot` (v2 → v3 migration keeps rows and adds `media_output`).

---

## D144 — Dependabot hygiene: grouped bumps, Solid majors ignored, `ui/dist` rebuild workflow (issue #8)

*2026-12-24*

**Decision.**

- **PR triage.** Merged `#2` (`typescript` 5.9.3 → 7.1.2) and `#4` (`syn` 2.0.119 → 3.0.10,
  both green). Took `vite` 8.4.4 from `#5` on `main` together with the regenerated
  `ui/dist` (Vite 8 builds and typechecks but changes asset hashes). Closed `#3`
  (`solid-js` 2.0.6) and `#6` (`@solidjs/router` 2.0.1): independent majors cannot
  satisfy the peer graph (`solid-js@2` needs `@solidjs/router@2` and vice versa).
- **`.github/dependabot.yml`.** Group Cargo minor+patch (`cargo-minor-patch`) and npm `/ui`
  minor+patch (`ui-minor-patch`) into one PR each; ignore semver-major for `solid-js` and
  `@solidjs/router` until the Solid 2 migration is intentional.
- **`.github/workflows/dependabot-dist.yml`.** On Dependabot PRs touching
  `ui/package.json` or `ui/package-lock.json`, run `npm ci && npm run build && npm run
  typecheck`, commit `ui/dist` to the PR branch when it changed, and re-dispatch `ci.yml`
  on that branch (`gh workflow run ci.yml --ref <head_ref>`) because pushes made with
  `GITHUB_TOKEN` do not trigger workflow runs.
- **Contributor wording (issue #7 follow-up).** `CONTRIBUTING.md` says CI runs the Rust
  sequence above and then the UI checks; `.github/PULL_REQUEST_TEMPLATE.md` states the
  N/A convention (write N/A with a short reason when an item does not apply).

**Why.** Open Dependabot PRs could not become green without manual follow-up, and the
UI manifest bumps could not update the committed `ui/dist` themselves (issue #8); the
contributor docs overstated what CI runs and the PR template had no N/A rule.

**Cost.** Minor/patch UI bumps lose per-package PR granularity; the auto-rebuild workflow
needs `contents: write` + `actions: write` for Dependabot PRs and one extra CI run when
`ui/dist` changes; Solid 2 majors require a manual coordinated migration.

**Refs.** `.github/dependabot.yml`; `.github/workflows/dependabot-dist.yml`;
`.github/PULL_REQUEST_TEMPLATE.md`; `CONTRIBUTING.md`; `ui/package.json`;
`ui/package-lock.json`; `ui/dist`.

---

## D145 — Conformance kit runs network provider plugins from its loopback stub; spec drift fixes

*2026-12-24*

**Decision.**

- **Loopback stub host allowlisted.** The kit passes the descriptor's `hosts` plus
  `127.0.0.1` as the runtime host allowlist to `provider_host::install/invoke` (deduped);
  `validate` still checks the unmodified descriptor hosts. Every `url`-kind setting
  (`base_url`, `tools_base_url`) is already rewritten to `http://127.0.0.1:<port>/kit`, so
  the allowlist must admit the stub host or network plugins reject every outbound fetch
  (`host "127.0.0.1" is not in the plugin's allowlist`).
- **Catch-all stub paths.** The stub keeps `/kit/install`, `/kit/chat` and the direct
  `/kit/{surface}` contract envelopes for the test plugin and adds a `/kit/{*path}`
  catch-all that answers network plugins' upstream API shapes with canned responses:
  OpenAI-style SSE/complete `/chat/completions`, `/embeddings`, `/images/generations|edits`;
  aimlapi `/v1/tools*` and `/v2/video/generations` + `/v2/generate/audio` (terminal
  jobs); monid `/v1/run` + `/v1/runs/*` run objects, `{}` for other `/v1/*` and
  `/public/v1/*`; hirebase `/v2/jobs/estimate` `{"cost":0}` and empty lists for other
  `/v2/*`; fal queue submit (multi-segment POST)/poll `COMPLETED` pointing at
  `{base}/_fal/status` / `{base}/_fal/result`, with `{"images":[...]}` at the result.
  Unknown paths are 404. Raw request bodies are read as bytes (binary/multipart bodies
  are accepted, not rejected as non-UTF-8). No real upstream is called.
- **Surface-aware checks.** `opaque_tool_call` probes the first `tool` entry, else the
  first `media` entry, invoked on that entry's surface (`Surface::Tool` / `Surface::Media`;
  fal accepts only `media`); the check is skipped as `ok` when neither exists. A plugin
  without a chat model gets `ok chat_stream: skipped: no chat model in descriptor` and
  `ok budgets` with `first_event=n/a (no chat model)`; `error_return` falls back to the
  opaque invoke on its surface when there is no chat model (so tool/media plugins still
  exercise the missing-required-setting path). The test plugin's behavior is unchanged.
- **Regression test.** `crates/conformance/tests/run_network_plugins.rs` runs the kit on
  the five built provider wasms (hirebase, monid, openrouter, fal, aimlapi).
- **Spec drift.** `spec/implementation-plan.md` file manifest lists
  `crates/atomic-router/tests/p9_cost_prompt.rs`, `p10_wire_media.rs` and
  `crates/conformance/tests/run_network_plugins.rs`, and its conformance-kit paragraph
  matches the stub/checks above; `spec/data-shapes.md` no longer claims `details.field` on
  data-plane OpenAI envelopes for `/v1/responses` and `/v1/images/generations` — the
  `RouterError` sets `details.field`, the data-plane envelope carries no `details` (D114),
  and the message names the field.

**Why.** Acceptance verification (verify-p0.md bug 1) showed the conformance CLI failed
`opaque_tool_call` on every real network plugin before reaching the invalid-input verdict;
the plan's workspace tree omitted two new integration tests (bug 2); and the data-shapes
validation prose contradicted D114 and the emitted OpenAI envelope (bug 3).

**Cost.** The stub hardcodes the five shipped providers' upstream path shapes; a new
network provider with a different path scheme needs a stub branch (404 surfaces clearly),
and chat-less plugins leave `first_event_ms` unmeasured. Skipped checks do not exercise a
surface the descriptor does not declare.

**Refs.** `verify-p0.md` bugs 1–3; `crates/conformance/src/matrix.rs`;
`crates/conformance/tests/run_network_plugins.rs`; `spec/implementation-plan.md` (file
manifest, conformance kit); `spec/data-shapes.md` §5; `spec/provider-contract.md` (worked
opaque call); D114, D138.

---

## D146 — Conformance kit budget overrides; network-plugin test uses generous budgets

*2026-12-24*

**Decision.**

- **`Budgets` + `run_with`.** `crates/conformance` exposes `Budgets { describe_ms,
  install_ms, first_event_ms }` with `Default` equal to the contract defaults (5 s /
  30 s / 30 s) and `run_with(path, Budgets) -> Report`; `run(path)` delegates to
  `run_with(path, Budgets::default())`, so the kit's default budget checks are unchanged
  and still exercised by `p6_conformance_against_test_plugin` and the unit tests. The
  budget check detail always prints measured/budget timings, pass or fail.
- **CLI env overrides.** `atomic-router-conformance` reads
  `ATOMIC_ROUTER_CONFORMANCE_DESCRIBE_MS`, `ATOMIC_ROUTER_CONFORMANCE_INSTALL_MS` and
  `ATOMIC_ROUTER_CONFORMANCE_FIRST_EVENT_MS` (integer milliseconds; invalid value exits
  2) and passes them to `run_with`.
- **Network-plugin test budgets.** `crates/conformance/tests/run_network_plugins.rs`
  runs the kit with `Budgets { describe_ms: 120_000, install_ms: 120_000,
  first_event_ms: 120_000 }` on the five provider wasms; failure output includes the
  path and the per-check lines with timings. Every other check is unchanged.

**Why.** `p6_conformance_against_provider_plugins` failed on the slow GitHub runner
with `describe: 13279 ms exceeds describe_ms 5000 ms` (and `budgets: exceeded:
describe_ms`; install 11059 ms < 30000 ms) — a cold wasmtime compile, not a plugin
regression. The test checks contract/surface conformance, not host speed, so its
budgets should not be a runner-speed gate while the kit's default rules stay intact.

**Cost.** The network-plugin test no longer fails on a pathological >120 s compile
time (the real boot paths enforce their own budgets); the CLI env vars add a second way
to configure budgets besides the library API.

**Refs.** `crates/conformance/src/{matrix,lib,main}.rs`;
`crates/conformance/tests/run_network_plugins.rs`; `spec/implementation-plan.md`
(Provider conformance kit); D145.

---

## D147 — Provider contract 0.2.0: dynamic catalogs (`sync`, `catalog_ttl_s`), raised caps, unknown prices and the merge cap (supersedes D119)

*2026-12-24*

**Decision.**

- **Contract bump to `atomic-router:provider@0.2.0` (D57, D84).** The WIT package and the
  `describe().contract` predicate both move to `atomic-router:provider@0.2.0` (adding
  record fields, an export and an import is breaking). The exact WIT is fixed in
  `spec/provider-contract.md`; the deltas are: `descriptor` gains `dependencies: list<string>`
  and `catalog-ttl-s: u32`; `types` gains `sync-report { message: option<string> }`; the
  `provider` interface gains `sync: func() -> result<sync-report, provider-error>`; `host-api`
  imports `types.{surface, provider-error, call-result}` and gains `plugin-call` +
  `call-plugin` (D148). Every guest crate (`provider-aimlapi`, `provider-openrouter`,
  `provider-fal`, `provider-monid`, `provider-hirebase`, `test-plugin`, the new
  `provider-atomic-mail`, `provider-jev`, `provider-jobs`, `test-dep-plugin`), the guest SDK
  re-export, `provider-host` (`bindings.rs` `CONTRACT`), the conformance fixtures
  (`fixtures/wasm/incompatible.wasm` rebuilt with the 0.2.0 string while typed 0.1.0),
  `shared::validate`, tests, `wit/provider.wit`, `spec/`, `README.md`, `CONTRIBUTING.md`,
  `.github/ISSUE_TEMPLATE/plugin.yml`, `llms.txt` and `skills/add-a-plugin/SKILL.md` move to
  0.2.0 in one change; no 0.1.0 compatibility shim (installing an old module yields
  `incompatible` as today).
- **Dynamic catalog by default — the rules.**
  - `describe()` returns the plugin's static descriptor (settings, hosts, skills,
    dependencies, `catalog_ttl_s`, static entries/models) **plus the last persisted catalog
    snapshot** from its own `/data` directory; it never needs network and works with no
    settings set. A missing or malformed snapshot yields the static descriptor, never an
    error.
  - The snapshot is plugin-owned, under `/data`, format plugin-private, **JSON** (one file
    e.g. `/data/catalog.json`, with a schema version), written atomically (temp file in
    `/data` + rename). JSON is chosen over SQLite: the guest has no bundled SQLite
    (`rusqlite`'s bundled C build does not target `wasm32-wasip2` without a C toolchain),
    WASI 0.3 gives a read/write `/data` preopen, and measured snapshots (≤ ~5 MB; monid
    5,202 endpoints) fit well inside `memory_mib = 256`. The host never reads the file; it
    only enforces the `describe()` descriptor.
  - `sync()` fetches the provider's live list(s), writes the snapshot, and returns
    `ok(sync-report)`. With a required setting unset it must return `ok` without network
    and leave the snapshot unchanged. It is bounded by the new `[timeouts] sync_ms = 180000`
    (monid's sequential 5,202-item cursor sync measured ~100 s on 2026-12-24; fal's 1,500
    models via 15 cursor pages took ~11 s; aimlapi's 2 requests ~3 s). A sync failure, trap
    or timeout keeps the previous snapshot, sets `plugins.sync_error`, and **never** fails
    `describe()`.
  - **Host triggers.** (1) Install/reinstall: after a successful `install()` hook, if
    `catalog_ttl_s > 0`, call `sync()` (budget `sync_ms`), then `describe()` again and
    re-ingest the catalog; a sync failure leaves the plugin `active` with its pre-sync
    catalog and `sync_error` set (install still succeeds — only the hook decides
    `install_failed`). (2) `admin_plugins_refresh`: for `catalog_ttl_s > 0` describe →
    if ok, `sync()` → describe → ingest; sync failure keeps the catalog, sets `sync_error`,
    returns 200 `Plugin` with `status = active`. (3) A background
    `catalog_sync_loop` in the composition root runs immediately after the readiness line and
    every `[limits] catalog_check_interval_s = 60` (0 disables the loop): for each active
    plugin with `catalog_ttl_s > 0` and `now - synced_at >= catalog_ttl_s * 1000`, single
    flight, `sync()` then `describe()` + ingest, failures logged WARN and recorded in
    `sync_error`, success sets `synced_at = now` and clears `sync_error`. (4) Boot describes
    active plugins from their snapshots as today (fast, no network). (5) Lazy refresh on a
    lookup miss is unchanged (describe only, `refresh_min_interval_ms`, single flight D99):
    the snapshot is already on disk, the background loop owns syncing.
  - **Removed remote entries.** Ingestion keeps the existing D109 replacement semantics:
    rows no longer in the descriptor are deleted (operator price edits on surviving rows are
    kept), the FTS index is rebuilt in the same transaction, aliases pointing at removed
    models resolve `unknown_model` until re-pointed (D105), and `tools/list` / `search_tool`
    see the change on the next call (`tools/listChanged` stays `false`).
  - **Declaration.** `descriptor.catalog-ttl-s: u32` (seconds; 0 = static catalog, the host
    never calls `sync()`; validation `0..=2_592_000`). There is no separate `dynamic` flag:
    a non-zero TTL is the declaration.
- **Caps (per descriptor), raised from the measured catalogs.** `MAX_MODELS = 8192`,
  `MAX_ENTRIES = 8192`, `MAX_DESCRIPTOR_BYTES = 16 MiB` (serialized descriptor JSON;
  new), settings ≤ 64, hosts ≤ 64, skills ≤ 16 unchanged. Measured 2026-12-24:
  fal 1,500 models (`GET https://api.fal.ai/v1/models`, cursor, 100/page, unauthenticated
  listing); openrouter 489 models (`GET https://openrouter.ai/api/v1/models`, structured
  per-token pricing); aimlapi 1,511 model rows / 793 unique ids (`GET
  https://api.aimlapi.com/v1/models?include=pricing`) + 979 Agent Tools (`GET
  https://tools.aimlapi.com/v1/tools`); monid 5,202 endpoints (`GET
  https://public/v1/endpoints` → `https://api.monid.ai/public/v1/endpoints`, cursor,
  50/page); jev 2 aliases (`GET https://api.typesafe.ai/v1/models`) + 3 versioned ids;
  hirebase 15 static tools (no listing endpoint: `/v2/tools`, `/v2/openapi.json`,
  `/v2/meta/tools` are 404).
- **Unknown / unavailable price is valid: `{"currency":"USD","rules":[]}`.** No rule →
  cost 0 unless the module reports `measures.usd`; `sort_price` stays the 1e30 sentinel
  (sorts last, D86); `/v1/models?include=pricing` reports the absent token rates as
  `null`. Free per-call services declare a zero-rate `calls` rule instead
  (`sort_price` 0). fal's dynamic entries (no structured price in the listing API) and
  every catalog whose provider exposes prose pricing use empty rules; the existing 8 fal
  `media` entries keep their static per-call estimates.
- **Prompt-explosion remedy (supersedes D140's defaults).** `[tools] merge` defaults to
  `"matching"`; new `[tools] merge_max = 64` (0 = uncapped, validation 0..=1024) caps the
  merged catalog entries after filtering, keeping the first `merge_max` in `mcp_name`
  ascending order (so `all` and `matching` are both bounded). Measured: with monid's 5,202
  entries, `all` uncapped would merge ~2 MB of tool JSON into every chat request; 64
  entries stay in the tens of KB, and `prompt_breakdown.merged_tools` reports the capped
  merge. `tools/list` keeps its 100-item page and opaque cursor (monid = 53 pages);
  `search_tool` keeps FTS5 + limit ≤ 50.
- **Best-practice rule** (written into `skills/add-a-plugin/SKILL.md` and the docs): *a
  plugin's exposed resource list — models, tools, media, pricing — is dynamic by default:
  sync the provider's live list into a `/data` snapshot, persist it atomically, expose it
  through `describe()`, and declare a TTL. Static lists are for fixed protocol surfaces
  only. A new model/tool/price on an existing surface needs no new plugin version; a new
  API surface or protocol shape does.*
- **Per existing plugin.** fal: the whole catalog — every `api.fal.ai/v1/models` endpoint
  as a `media` entry named `fal_<endpoint slug>` with a permissive `input_schema` (the
  listing carries no schema), description from metadata + `model_url`, the 8 curated
  entries kept (their endpoints skipped in the dynamic set) and a static `fal_schema`
  helper (fetches `fal.ai/api/openapi/queue/openapi.json?endpoint_id=<id>`); hosts
  `api.fal.ai`, `fal.ai`, `queue.fal.run`; TTL 86400. aimlapi: all `/v1/models` rows
  mapped to surfaces/prices (static 14-model baseline as pre-sync fallback) plus the 979
  Agent Tools as `tool` entries `aimlapi_tools_<slug>` mapped to `tools_run` (static 8
  entries kept); TTL 86400. openrouter: all 489 chat models with per-1M prices and
  capability derivation from architecture/supported_parameters + the embeddings list;
  TTL 86400. monid: all 5,202 catalog endpoints as `tool` entries
  `monid_<provider>_<endpoint slug>` (name normalized, > 128 chars → hash suffix) using
  the generic `monid_run` composite schema (static 8 entries kept); TTL 86400. hirebase:
  15 tools stay static (`catalog_ttl_s = 0`) until the provider exposes a listing; a new
  tool is a new plugin version. atomic-mail: MCP `tools/list` (14 tools, D149). jev:
  `/v1/models` aliases + static versioned ids (D150). jobs: static 6 tools (D151).

**Why.** Static descriptors made a plugin stale the day a provider added a model or tool
(fal hand-picked 8 of 1,500 endpoints; aimlapi 14 of 793 model ids; monid 8 of 5,202
endpoints; openrouter 26 of 489 models). The contract already gives plugins a private
`/data` and an `install()` hook; `sync()` + `catalog_ttl_s` makes the live list a
first-class, host-scheduled part of the descriptor with the existing refresh/ingest path,
without a new data shape at the router boundary. The merge cap is required once catalogs
are thousands of entries: D140 measured ~5,441 prompt tokens for 10 entries.

**Cost.** `describe()` payloads reach megabytes on monid; validation and the catalog
transaction grow with the catalog (the per-entry `mcp_name` uniqueness probe in
`catalog::prepare` must become a set check); the background loop spends provider quota
and up to `sync_ms` CPU per stale plugin; fal dynamic entries have generic schemas until
the agent calls `fal_schema`; hirebase cannot sync; `matching` can miss entries whose tags
do not appear in the request text (operators can set `merge = "all"` with `merge_max`).
Snapshot files live in the plugin data dir (disk growth bounded by the plugin).

**Refs.** D119, D57, D84, D109, D104, D140, D86, D62; `wit/provider.wit`;
`spec/provider-contract.md`; `spec/data-shapes.md` §§1, 2, 3, 6, 7, 9;
`spec/implementation-plan.md`; `spec/L3-flows/{provider-load,catalog-discovery}.md`;
`crates/provider-host/src/{bindings,invoke,host_api,lib}.rs`; `crates/catalog/src/*`;
`crates/store/{migrations/0004_*,src/{plugins,catalog}.rs}`; `crates/control/src/plugins.rs`;
`crates/atomic-router/src/lib.rs`; `crates/shared/src/{validate,surface,price}.rs`;
`crates/config/src/schema.rs`; `config/default.toml`; `crates/conformance/src/matrix.rs`;
`crates/test-plugin/src/lib.rs`; all provider crates; `skills/add-a-plugin/SKILL.md`.

**Tests.** WIT 0.2.0 type check + `sync` export in the conformance kit; descriptor
validation for `catalog_ttl_s` range, `dependencies`, 8192 caps and the 16 MiB descriptor
cap; catalog ingest/replace removes gone rows and keeps operator prices; sync triggers
(install, admin refresh, background loop with a fake clock/TTL, failure keeps snapshot and
sets `sync_error`, missing settings no-op); host-integration test with a dynamic
test-plugin fixture (static descriptor before sync, snapshot after, stale TTL background
sync writes new entries, sync failure keeps old catalog); `[tools] merge` default is
`matching`, `merge_max` caps to `mcp_name`-first N for `all`/`matching`, record
`prompt_breakdown.merged_tools` matches the capped set; `/v1/models?include=pricing`
reports `null` for empty rules; config validation for `merge_max`, `sync_ms`,
`catalog_check_interval_s`.

---

---

## D148 — Plugin dependencies: `descriptor.dependencies`, the `call-plugin` host import, resolution, attribution and the uninstall guard

*2026-12-24*

**Decision.** Plugins become composable: a plugin may declare other installed plugins as
dependencies and call their catalog entries and models through the host. A **combo
plugin** is an ordinary provider module whose tools compose dependencies; it is not a new
plugin kind. Plugins therefore sit at different abstraction levels (provider connector →
combo workflow, D151).

- **Descriptor.** `descriptor.dependencies: list<string>` (static, not part of the synced
  snapshot), ≤ 16 entries, unique. Each entry is one of three ids:
  - `github:<org>/<repo>:<tag>:<asset>` — a pinned plugin id;
  - `github:<org>/<repo>:<asset>` — a plugin key; resolved at install time (below);
  - `local:<stem>` — a local plugin key that must already be installed (dev story: a local
    combo declares the local stems of the providers it was built against).
  Validation (`shared::validate`, on install and refresh): each id parses; no duplicates;
  no dependency whose key equals the declaring plugin's own key; a cycle across the
  installed graph → 400 `invalid_descriptor` (`details.errors` names the cycle) on install
  or refresh. The descriptor is rejected otherwise as today. Dependencies are stored on the
  plugin row (migration `0004`: `plugins.dependencies TEXT NOT NULL DEFAULT '[]'`,
  `plugins.catalog_ttl_s INTEGER NOT NULL DEFAULT 0`, `plugins.synced_at INTEGER NOT NULL
  DEFAULT 0`, `plugins.sync_error TEXT`).
- **WIT (exact; in `spec/provider-contract.md`).** `host-api` uses
  `types.{surface, provider-error, call-result}` and adds
  `record plugin-call { plugin: string, surface: surface, model: option<string>, entry:
  option<string>, payload: list<u8> }` and
  `call-plugin: async func(call: plugin-call) -> result<call-result, provider-error>`.
  `plugin` is the declared dependency string (or its key form); `payload` is the same
  normalized request envelope the router would send to the dependency's own `invoke`
  (`atomic-router.tool/media/decision/chat/embedding/audio_*.request/v1`); the result is
  the same normalized response envelope (or stream). No second payload shape.
- **`call-plugin` semantics (host).** The host resolves the caller's `plugin_key` from the
  call state and requires `plugin` to match one of the caller's declared dependencies
  (declared string or its plugin key) — anything else is
  `provider-error{status: 400, code: "dependency_not_declared"}`. The dependency must be
  installed and not `incompatible` (`502 dependency_unavailable`; `status = error` plugins
  are callable like routing). Supported surfaces: `tool`, `media`, `decision`, `chat`,
  `embedding`, `audio_tts`, `audio_stt` (`400 unsupported_surface` for `realtime`). The
  host checks the dependency's catalog: `entry` must be a `manifest.name` of the matching
  kind (`404 unknown_entry`), `model` must be a declared model of that surface
  (`404 unknown_model`). The nested `invoke` runs in the dependency's own sandbox — its
  bytes, its settings snapshot, its hosts allowlist, its `/data`, its CPU/memory budget
  and its surface deadline (`decision_ms`/`tool_run_ms`/`media_ms`/`embedding_ms`/
  `audio_ms`, or `total_ms` for chat), capped by the remaining outer invocation deadline
  and a recursion depth limit of 8 (`502 dependency_depth`). The dependency's own
  `provider-error` propagates verbatim; host timeouts map to `{504, "timeout"}`.
- **Install resolution (recursive, per-plugin atomic — partial across plugins).** After a
  pre-hook `describe()` exposes `dependencies`, `control::install_source` computes the
  closure before writing anything: an already-installed key satisfies any dependency on
  that key (one installed version per key, D39); a missing pinned id resolves to itself; a
  missing key form resolves to (a) the dependent's own GitHub tag when the dependent is a
  GitHub install in the same `<org>/<repo>`, else (b) the repository's latest release tag
  from `GET {github_base}/<org>/<repo>/releases/latest` (read the redirect `Location`
  `/releases/tag/<tag>`, no API rate limit; `ATOMIC_ROUTER_GITHUB_TOKEN` when set, D152).
  Each missing dependency is fetched, described (to learn its own dependencies), and the
  graph is checked for cycles; dependencies install first in topological order, each its
  own normal atomic install. If a dependency fails, the dependencies already installed in
  this operation stay installed (they are standalone plugins) and the dependent's install
  is rolled back with `install_failed`, `details.stage = "dependency"`,
  `details.dependency = <declared id>` (502). A missing `local:<stem>` dependency is 400
  `invalid_request`, `details.field = "dependencies"`. `admin_plugins_install` and boot
  share this resolver; `[plugins] default` needs only top-level ids because the resolver
  pulls dependencies transitively, and boot additionally checks every active plugin's
  declared dependencies (installing missing ones with the same rules; on failure the
  plugin stays active and the dependency is listed as missing).
- **Settings.** A dependency keeps its own settings (`get-setting` inside the dependency
  returns the dependency's values); a combo declares no duplicate keys for dependency
  settings and cannot read them. The operator sets each dependency's key as usual.
- **Cost and record attribution.** One `requests` row per client operation (unchanged).
  The caller's own invocation writes its attempt row as today (plugin_id = caller,
  entry/provider_model = caller-local, its own usage/price). Every nested `call-plugin`
  invocation appends one `request_attempts` row to the **same** request: `kind` =
  `tool`/`media`/`model` (decision and other standardized surfaces are `model`),
  `plugin_id` = dependency installed id, `entry`/`provider_model` = dependency-local name,
  with the dependency's status, latency, tokens, usage and cost; `attempt_index` is
  allocated from one per-request counter in occurrence order (outer attempt first). No new
  table or column: `request_id` is the parent link, `requests.*` sums already aggregate
  all attempt rows (D105), so nested cost lands in `requests.cost_usd`, the budget
  (D141), `by_plugin` counts and CSV unchanged. The host threads a call context
  `{request_id, attempt_counter, depth, outer_deadline, telemetry_sink}` into
  `HostInvocation`; nested attempts are emitted through the sink while the outer call is
  still running. A failed nested call still writes its attempt row (status error/timeout,
  error code) and does not by itself fail the outer call — the caller decides.
- **Uninstall guard.** `admin_plugins_remove` returns 409 `conflict` with
  `details.dependents = [installed plugin ids declaring the dependency]` when dependents
  exist, unless `force = true` (REST `DELETE /plugins/{id}?force=true`, MCP flat `force`
  arg). Forced removal leaves dependents installed and their calls answer
  `dependency_unavailable`; the admin view shows the missing dependency.
- **Admin views.** `Plugin` gains `dependencies: [string]` (declared, as written),
  `missing_dependencies: [string]` (declared ids not installed or `incompatible`, computed
  on read), `catalog_ttl_s`, `synced_at`, `sync_error`. `admin_plugins_list` /
  `admin_plugins_get` / `admin_plugins_refresh` return them; the admin UI plugin detail
  lists dependencies with installed/missing state, sync time and last sync error, and the
  remove dialog lists dependents and offers force.
- **Conformance and test-plugin.** `crates/test-dep-plugin` (new, asset
  `atomic_router_test_dep_plugin.wasm`) exposes tool `dep_echo`. `test-plugin` gains the
  feature `dep-caller`: descriptor dependency `local:atomic_router_test_dep_plugin`, tool
  `call_dep` (calls `dep_echo` via `call-plugin`) and `call_undeclared` (calls an
  undeclared key). The kit gains a dependency map (`--dep <declared-id>=<wasm path>`, and
  `run_with` taking it) and checks: `dependencies` (descriptor validity: ids, duplicates,
  self, cycle), `call_plugin` (round-trip success, envelope, dependency provider-error
  propagation, undeclared rejection) and prints `skipped: no dependencies` when a module
  declares none. The network-plugin test builds all shipped wasms and maps the `jobs`
  plugin's three dependencies to their local builds so `jobs` is covered offline.

**Why.** Workflows like the job hunt (D151) compose independent providers — Hirebase
data, agentic mail, Jev decisions — that know nothing about each other. Doing the
composition in a combo plugin keeps every provider standalone and lets a new abstraction
level ship as a plugin without touching the router. Existing machinery covers most of the
cost: the catalog already addresses entries by plugin-local name, the settings snapshot is
per plugin, `invoke` is already generic, and `request_attempts` already aggregate into one
request row.

**Cost.** Nested invocations hold two wasm instances (outer parked on an async host call,
inner running) against `max_instances = 64` and add latency (deadlines nest); records grow
by one attempt per nested call; dependency failures are a new error surface to document;
the uninstall guard adds a `force` flag to one admin op; the graph resolver and call sink
are new code in `control`, `provider-host`, `catalog` and `telemetry`.

**Refs.** D57, D63, D68, D84, D90, D99, D105, D141, D147; `spec/provider-contract.md`;
`spec/data-shapes.md` §§1, 6, 8, 9; `spec/L3-flows/{provider-load,mcp-tool-call}.md`;
`crates/provider-host/src/{host_api,invoke,lib}.rs`; `crates/control/src/plugins.rs`;
`crates/catalog/src/refresh.rs`; `crates/store/migrations/0004_*`;
`crates/store/src/{plugins,records}.rs`; `crates/telemetry/src/*`;
`crates/ingress/src/attempts.rs`; `crates/mcp/src/tools.rs`;
`crates/conformance/src/{lib,matrix,main}.rs`; `crates/test-plugin/src/lib.rs`;
`ui/src/pages/PluginDetail.tsx`, `ui/src/pages/Plugins.tsx`.

**Tests.** Validation (bad id, duplicate, self, cycle, > 16); install closure with a
loopback GitHub stub (`ATOMIC_ROUTER_GITHUB_BASE_URL`): pinned id, same-repo key → same
tag, cross-repo key → `/releases/latest` redirect, already-installed satisfies, missing
local dep 400, dependency failure → 502 `install_failed` stage `dependency` with the
earlier dependency kept; boot default transitive install and boot dependency repair;
`call-plugin` success (tool + decision envelopes), undeclared, unavailable, unknown
entry/model, depth limit, timeout, dependency provider-error propagation; nested attempts
on the same request (count, order, plugin_id, summed cost, by_plugin, budget);
`admin_plugins_remove` 409 `details.dependents` and `force=true`; admin views
`dependencies`/`missing_dependencies`; conformance `dependencies` + `call_plugin` checks;
test-plugin `dep-caller` feature; migration 0004 from a 0003 database.

---

---

## D149 — `provider-atomic-mail`: the hosted Atomic Mail MCP as a dynamic tool plugin

*2026-12-24*

**Decision.** New guest crate `crates/provider-atomic-mail` (asset
`atomic_router_provider_atomic_mail.wasm`, package `atomic-router-provider-atomic-mail`,
contract 0.2.0) wraps Atomic Mail's hosted Streamable-HTTP MCP server as MCP `tool`
entries. Verified live 2026-12-24 with an inbox API key: `https://mcp.atomicmail.ai/mcp`,
`Authorization: Bearer <inbox-api-key>`, stateless JSON responses (no session header),
`initialize` protocol `2025-06-18`, `tools/list` returns 14 tools: `read_inbox`,
`read_message`, `search_messages`, `send_email`, `reply_to_message`, `list_agents`,
`search`, `fetch`, `send_invite`, `update_invite`, `cancel_invite`, `list_invites`,
`respond_to_invite`, `help`.

- **Settings / hosts.** `api_key` (secret, required), `base_url` (url, default
  `https://mcp.atomicmail.ai/mcp`); hosts `["mcp.atomicmail.ai"]`; no models.
- **MCP client over `host-api.http-fetch`.** Every call POSTs JSON-RPC 2.0 with
  `Authorization: Bearer <api_key>`, `Content-Type: application/json` and
  `Accept: application/json, text/event-stream`. Sequence: `initialize` (protocolVersion
  `2025-06-18`, capabilities `{}`, clientInfo `{name: "atomic-router-provider-atomic-mail",
  version}`) then `tools/list` or `tools/call`. No `mcp-session-id` is sent or required
  (stateless; one request per operation). Responses are read as `application/json` (one
  JSON-RPC object) or `text/event-stream` (concatenate `data:` lines, take the JSON-RPC
  object whose `id` matches; comments/keep-alives ignored; bounded by the host's 64 MiB
  response cap). A JSON-RPC `error` → `provider-error{502, "upstream_error", message}`
  (bounded); an HTTP failure maps like the other modules (upstream status and bounded
  body); an MCP result with `isError: true` is an opaque response `is_error: true`
  (content blocks verbatim).
- **Dynamic catalog.** `catalog_ttl_s = 86400`; `sync()` calls `initialize` +
  paginated `tools/list` (cursor, ≤ 10 pages), writes the tool list to
  `/data/catalog.json` atomically; with `api_key` unset it returns `ok` and leaves the
  snapshot (so a keyless default install succeeds). `describe()` returns one `tool` entry
  per snapshotted MCP tool: local name `mail_<tool>` (e.g. `mail_send_email`,
  `mail_read_inbox`), description and `input_schema` from the MCP tool (`inputSchema`
  object; non-object → `{"type":"object","additionalProperties":true}`), tags
  `["mail","email","atomic-mail"]`, price `{"calls": 0.0}` (free per call; upstream quota
  limits apply), `output_schema` from the MCP tool's `outputSchema` when it is an object
  (else none). Snapshot entries are ordered with `mail_help`
  first so the conformance kit's first-entry opaque call is a free read; with no snapshot
  the descriptor has no entries. Setting `api_key` after install makes entries appear on
  the next background sync tick (≤ `catalog_check_interval_s`) or `admin_plugins_refresh`.
- **Invoke.** `surface = tool`, `entry = mail_<tool>` → `tools/call` with the dependency
  MCP tool's original name and the opaque request's `arguments` object verbatim; result
  `content` blocks → opaque `content`, `isError` → `is_error`, usage
  `{"measures":{"calls":1}}` (no per-call USD). Missing `api_key` → 400
  `configuration_error` (like the other modules). Unknown `entry` → 400
  `invalid_request`.
- **Skill.** Bundled `atomic-mail` skill: the 14 tools, the send rule ("never call
  `send_email`/`reply_to_message`/`send_invite` without showing the user the exact
  recipient, subject, body and attachment and getting explicit confirmation"), the free
  inbox limits (100 messages/day, 50 recipients/message, 1 MB attachment, 100 MB storage),
  and that the mailbox may be a custom-domain key.
- **Security / caveats.** Sending is an external side effect the router cannot verify;
  confirmation is a skill/workflow rule (the `jobs` combo enforces it with `confirm:true`,
  D151). Mail content leaves the machine to Atomic Mail; the key is an inbox API key
  (treat as a secret setting); `help` is the discovery tool when a tool description is
  unclear.
- **Why not JMAP directly.** The issued credential is an Atomic Mail inbox API key for the
  hosted MCP server; JMAP needs account credentials/a JWT the key does not carry. The
  hosted MCP is the supported API, and `tools/list` makes the plugin's tool catalog dynamic
  for free; a future JMAP plugin would be a separate module.

**Why.** Gives the router a real email channel (the missing piece for application
submission in D130's `jobs` workflow) with zero custom protocol work: one small HTTP
JSON-RPC client over the existing `http-fetch`, the existing opaque envelopes, and the D147
dynamic-catalog path.

**Cost.** 14 more catalog entries (trivial); one extra `initialize` request per call
(stateless); a new external data flow (email content) and a send side effect documented
in the skill; no push/subscription (sync is TTL-based).

**Refs.** D147, D66, D90, D151, D135, D69; `spec/provider-contract.md`;
`spec/data-shapes.md` §§9; `spec/security.md`; `crates/provider-atomic-mail/*`;
`skills/atomic-mail/SKILL.md`; `docs/keys-needed.md`.

**Tests.** Unit: JSON-RPC build/parse (JSON and SSE responses, id matching, JSON-RPC
error → provider error, isError mapping, paginated tools/list, missing key → sync no-op,
snapshot round-trip, entry naming, schema fallback). Live smoke (never in CI): with
`ATOMIC_MAIL_API_KEY`, refresh the plugin and assert 14 `mail_*` entries, call
`mail_read_inbox` (free) and one self-send `mail_send_email` to the same mailbox.

---

## D150 — `provider-jev`: TypeSafe System One on the decision surface

*2026-12-24*

**Decision.** New guest crate `crates/provider-jev` (asset `atomic_router_provider_jev.wasm`,
package `atomic-router-provider-jev`, contract 0.2.0) exposes TypeSafe's Jev decision model
(`POST https://api.typesafe.ai/v1/systemone`, `Authorization: Bearer <token>`,
`GET /v1/models`, OpenAPI at `https://api.typesafe.ai/openapi.json`) on the existing
`decision` surface. No new surface and no second payload shape: the decision envelopes are
extended additively.

- **Decision envelope extension (still `atomic-router.decision.request/v1` /
  `.response/v1`).** Request questions gain an optional `"type"`: `"choice"` (default when
  omitted — the existing shape), `"noul"`, `"score"`, `"box"`. `prompt` is the Jev
  `instructions`. Optional per-question `criteria`: `{"true"?, "false"?}` for `noul`
  (strings or JSON values, passed through), an ordered array (1–10 items) for `score`;
  `choice` keeps `options: [{value, description?}]` (mapped to Jev `criteria`);
  `box` takes no extra field (the image is in `state`/`assets`). The request gains an
  optional top-level `"assets": {"<placeholder>": {"mime": "image/png"|"image/jpeg",
  "data_base64": "…"}}`; placeholders appear inside `state`/`prompt`/criteria strings.
  Responses keep `question_id`, `type` and `confidence` where the type has one, and add the
  type's answer fields: `noul` (0–1 probability), `choice`/`probabilities` (existing),
  `score`/`legend`/`probabilities`, `box` (`{top,bottom,left,right}` fractions 0–1). The
  `/v1/decisions` wire passes `questions` through verbatim already; `assets` joins the
  top-level whitelist (`translation::decisions::DECISION_TOP_LEVEL`) and the normalized
  envelope; responses pass through. aimlapi's decision module keeps accepting default
  choice questions and rejects the new types with `invalid_request`.
- **Mapping to Jev.** Request: `questions[id] = {type, instructions: prompt, criteria?}`
  — `choice`: `{value: description ?? null}`; `noul`: Jev `criteria {true, false}` when
  present; `score`: ordered `criteria` array; `box`: no criteria. `state` is passed
  through (string/object/array). `assets` map to Jev `assets[placeholder] = {type:
  "image", format: png|jpg|jpeg, data_base64}` (mime mapped); when any asset is present the
  request sends the header `TypeSafe-Danger-Zone-Images: true` as the OpenAPI requires.
  Unknown question type or malformed question → 400 `invalid_request`.
  Response: answers mapped by type into the response envelope above; `usage` →
  `{input_tokens, output_tokens, cached_input_tokens: 0, measures: {"requests": 1}}`
  (`requests` is the required decision measure, D85).
- **Models / dynamic sync.** Static baseline models `jev-1.16.0`, `jev-1.14.0`,
  `jev-1.13.0` (documented versioned ids) plus `/v1/models` results merged by `sync()`
  (`catalog_ttl_s = 86400`; snapshot `/data/catalog.json`; today `/v1/models` returns the
  aliases `jev-latest`, `jev-preview`); all on `surface = decision`. Capabilities:
  `["vision"]` for `jev-1.16.0`, `jev-1.14.0`, `jev-latest`, `jev-preview` (text + PNG/JPEG,
  and box in ≥ 1.14); `[]` for `jev-1.13.0`.
- **Pricing.** Rules `[{"measure":"input_tokens","rate":0.042,"per":1000000},
  {"measure":"output_tokens","rate":0.0,"per":1000000},{"measure":"requests","rate":0.0,
  "per":1}]`: input $0.042/Mtok (intro 50% off through 2026-12-31 = $0.021/Mtok, noted in
  docs; the router keeps the list price — an operator can override with
  `admin_models_set_price`), output free. The zero `requests` rule gives `sort_price` 0
  (decision canonical usage is `{requests: 1}`); real cost comes from `input_tokens`.
  Limits: 64k context/request, 32k/question.
- **Settings / hosts / errors.** `api_key` (secret, required), `base_url` (url, default
  `https://api.typesafe.ai`); hosts `["api.typesafe.ai"]`. Error mapping: HTTP 400/422 →
  `provider-error{400, "invalid_request", detail}`; 401/403 → `{401, "unauthorized"}`;
  429 → `{429, "rate_limited"}`; other non-2xx → `{502, "upstream_error", bounded body}`;
  transport failure → `{502, "upstream_error"}`; missing key → 400 `configuration_error`.
  `sync()` with no key returns `ok` and keeps the snapshot.

**Why.** Jev is a decision-native model (`noul` probability, `choice`, `score`, `box`) that
the router's decision surface already models (D11, D17, D92); extending that envelope is
smaller than adding a surface or a tool wrapper, and it lets the `jobs` combo score
resumes against jobs through `call-plugin` (D151). The `noul`/`score` fields also make
the decision surface useful beyond Jev.

**Cost.** Four new question types and an `assets` field in the decision envelope (all
optional; existing clients and modules unaffected); `jev` exposes aliases and versioned
ids side by side (aliases may drift with `/v1/models`); decision `sort_price` is 0 because
pricing is token-metered; box/image requests need base64 payloads in `assets` and the
Danger-Zone header.

**Refs.** D11, D17, D85, D92, D147, D148, D151; `spec/provider-contract.md`;
`spec/data-shapes.md` §5; `crates/provider-jev/*`; `crates/translation/src/decisions.rs`;
`crates/provider-aimlapi/src/decision.rs`; `docs/keys-needed.md`.

**Tests.** Unit: choice mapping equals aimlapi's for default questions; noul/score/box
request and answer mapping; assets + Danger-Zone header; error mapping; sync merge of
`/v1/models` names with the static baseline; pricing rules. Live smoke (cheap, free read
plus one call): `GET /v1/models`, one `noul` decision on a short state (≈ a few hundred
input tokens, < $0.0001).

---

---

## D151 — `provider-jobs`: the job-hunt combo plugin and its `jobs` skill

*2026-12-24*

**Decision.** New guest crate `crates/provider-jobs` (asset `atomic_router_provider_jobs.wasm`,
package `atomic-router-provider-jobs`, contract 0.2.0) is a **combo plugin**: it owns no
provider connection, declares no settings and no hosts, and composes three dependencies
through `call-plugin` (D148):

```toml
dependencies = [
  "github:aimlapi/atomic-router:atomic_router_provider_hirebase.wasm",
  "github:aimlapi/atomic-router:atomic_router_provider_atomic_mail.wasm",
  "github:aimlapi/atomic-router:atomic_router_provider_jev.wasm",
]
```

Key-form ids in the same repository resolve to the dependent's own tag (D148), so all
three install with the combo at any release. No extra API keys: keys stay in the
dependency plugins' settings. `catalog_ttl_s = 0` (own tools are static), skills: `jobs`.
The 6 tools (all `kind = tool`, local names `jobs_*`, price `{"calls": 0.0}`; every call
reports `measures.calls = 1`; dependency costs are recorded on the same request as nested
attempts, D148):

1. **`jobs_profile`** — the interview state. Input `{action?: "get"|"set"|"reset"|"ingest"
   (default "get"), patch?: object, text?: string, file_base64?: string, filename?: string,
   mime_type?: string, consent_upload?: boolean, apply?: boolean}`. Output text JSON
   `{profile, complete, missing: [{field, question}], next_question}`. `get` returns the
   persisted `/data/profile.json` (empty skeleton when none) plus what is missing from the
   fixed field list (full name, email, phone, location, links, summary, experience[],
   education[], skills[], preferences{target_titles, locations, work_arrangement,
   seniority, salary_floor, visa}) and one templated `next_question` (the first missing
   field). `set` shallow-merges `patch` (known fields only, type-checked; 400
   `invalid_request` on a bad value), stores atomically, returns the same view. `reset`
   clears. `ingest` accepts an old resume as `text` or as `file_base64` + `filename` +
   `mime_type` (PDF/DOCX/text, ≤ 5 MB) and requires `consent_upload: true` (else
   `is_error: true` with the privacy prompt: the file is uploaded to Hirebase); it calls
   the dependency's `hirebase_embed_resume` (`{"text":…}` or `{file_base64, filename,
   mime_type}`, $0.002 on a paid plan, Free plan needs balance), returns
   `{parsed, applied:false}` (the parsed resume's fields as suggestions); the agent asks
   the user, then calls `set` with `apply:true` (or a patch) to merge them. No LLM runs in
   the plugin: the skill conducts the interview and the plugin stores the state.
2. **`jobs_create_resume`** — `{action: "brief"|"validate"|"save"|"get", resume?: string,
   format?: "markdown"|"text" (default markdown), job_id?: string, target_role?: string,
   target_company?: string}`. `brief` returns the profile, target, required sections and
   the anti-slop checklist (the skill writes the prose; the plugin is deterministic).
   `validate` checks `resume`: required headings (name/contact, summary, experience,
   skills, education), banned clichés (list below), first-person pronouns, bullets over
   ~220 chars, unresolved `[MISSING: …]` markers, dates present, at least one quantified
   achievement — returns `{ok, warnings:[{code, message}]}` and persists nothing. `save`
   validates then stores `/data/resume.md` (and `/data/resumes/<job_id>.md` when `job_id`
   is given) atomically; `get` returns the saved text. Optionally `embed: true` (with
   `consent_upload: true`) calls `hirebase_embed_resume` for semantic search (same
   consent/privacy rule as `ingest`).
3. **`jobs_find_companies`** — `{query?: string, use_resume?: boolean, filters?: {locations?,
   work_arrangement?: "Remote"|"Hybrid"|"In-Person", seniority?, industry?, job_category?,
   salary_min?, days_ago?}, limit?: 1..25 (default 10), estimate?: boolean,
   include_company_profiles?: boolean}`. `estimate: true` → `hirebase_estimate` with the
   same filters (free; returns billable job count + USD without spending). Otherwise
   `hirebase_neural_search` with `query` or the profile summary / saved resume summary
   (resume-based) plus structured `lexical` filters, or `hirebase_search_jobs` when only
   filters are given; optionally `hirebase_search_companies` for company profiles. Output
   `{companies: [{name, job_count, open_roles: [{job_id, job_title, company_name,
   location_raw, location_type, salary_range, application_link, date_posted}]}],
   estimate?, costs}` grouped by company. Every job returned costs 1 job ($0.005, Hirebase
   Free plan 1,000 lifetime).
4. **`jobs_get_contacts`** — `{company?: string, company_slug?: string, job_id?: string,
   roles?: [string], limit?: 1..10, task_id?: string, wait_ms?: 0..55000,
   enrich?: boolean}`. Calls `hirebase_insights` with `task_type: "contacts_extraction"`
   (plus `company_name`/`job_id`/filters as available; the insights endpoint dispatches
   the task type — verified against the live API in the implementation acceptance check)
   and polls `hirebase_task_status` with backoff inside `wait_ms`; if the task is not
   terminal it returns `{pending: true, task_id}` and a later call with `task_id` resumes
   polling. When finished returns `{contacts: [{name, title, company, linkedin_url?,
   email?, confidence?, source_urls?}], pending: false, costs}`; `enrich: true` runs the
   `enrich_contact` task for the top contacts (one task per contact, polled the same way).
   Task polling is free; the extraction charges one insights call ($0.01) — the output
   carries `costs`.
5. **`jobs_match`** — `{job_ids?: [string], jobs?: [object], resume?: string,
   model?: string (default "jev-latest"), include_must_haves?: boolean (default true)}`.
   Loads `/data/resume.md` when `resume` is omitted; fetches job details with
   `hirebase_get_job` for ids (1 job each when billed) or takes job objects from a previous
   result (avoids refetching). Builds **one** jev decision request (D150) via `call-plugin`
   (`surface = decision`, `model`, envelope `atomic-router.decision.request/v1`): state
   `{resume, jobs: [{id, title, company, description, requirements}]}` (≤ 8 jobs per call,
   context 64k/request) and per job a `score` question `fit_<job_id>` (rubric 0 no fit, 1
   weak, 2 partial, 3 strong, 4 excellent) plus, when `include_must_haves`, up to 4 `noul`
   questions `must_<job_id>_<n>` ("Does the resume satisfy this requirement: <text>?").
   Output `{matches: [{job_id, score, confidence, legend, probabilities, must_haves:
   [{requirement, probability}], rank}], model, usage, costs}` ranked by score then
   confidence. The resume and job text leave the machine to TypeSafe (Jev) — the skill
   says so before calling; cost is jev input tokens at $0.042/Mtok (typically < $0.001 per
   batch).
6. **`jobs_send_resume`** — `{to: string|[string], subject: string, body: string,
   attachment?: {filename, content_type?, data_base64} | {resume: true, format?:
   "markdown"|"text"}, confirm?: boolean, job_id?: string, company?: string, resend?:
   boolean, reply_to?: string}`. **Confirmation contract:** when `confirm` is not `true`
   the tool sends nothing and returns `is_error: true` with a preview
   `{to, cc?, subject, body, attachment: {filename, bytes}, resume_hash, job_id?}` and the
   text "show this to the user and call again with confirm:true". With `confirm: true` it
   checks `/data/applications.jsonl` for the same `(job_id|company, to, resume_hash)`
   within 24 h — a duplicate without `resend: true` returns `is_error: true` with the
   previous send; otherwise it calls the dependency's `mail_send_email` (`{to, subject,
   body, cc?, bcc?, reply_to?, attachments: [{filename, content_type, data_base64}]}` —
   the Atomic Mail tool schema, 1 MB attachment, ≤ 50 recipients), appends the send to
   `/data/applications.jsonl` (`{job_id?, company?, to, subject, resume_hash, filename,
   sent_at, result}`), and returns `{sent: true, to, subject, message_id?, result}`.

- **Bundled `jobs` skill.** Replaces the workflow half of the Hirebase `jobs` skill (D130):
  the hirebase plugin's bundled skill is renamed `hirebase` and trimmed to its 15 tools,
  meters and costs; the combo ships `jobs` — interview one question at a time into
  `jobs_profile`, anti-slop resume writing, resume validation loop, estimate-then-search,
  match with Jev, contacts, and **show-then-confirm** before `jobs_send_resume`; it states
  what data leaves the machine at each step (Hirebase upload for `ingest`/`embed`, Jev for
  `jobs_match`, Atomic Mail for the send) and the current costs/allowances (Hirebase Free:
  1,000 jobs / 100 companies / 25 insights / 5 salary benchmarks / 0 resume embeds; jev
  $0.042/Mtok input; Atomic Mail free inbox limits). It can write working files
  (`profile.md`, `resume.md`, `out/*.json`) like the old skill, but the plugin's `/data`
  copies are the source of truth for the tools.
- **Anti-slop resume rules (in the skill and echoed by `jobs_create_resume` `brief`/
  `validate`).** Truthful only — every fact comes from the profile (or the user's answer);
  gaps are `[MISSING: …]`, never invented. Modern single-column reverse-chronological
  layout; headline = target role; a 2–3 line summary that says what the candidate does and
  the strongest evidence; bullets start with a concrete past-tense verb + object + outcome,
  one line each (≤ ~220 chars), quantify only numbers from the profile; no
  “passionate / results-driven / detail-oriented / dynamic professional / proven track
  record / leverage / spearhead / synergy / rockstar / ninja / wear many hats”, no
  adjectives without evidence, no first-person pronouns, no buzzword keyword salad; ATS-safe
  headings and no tables/columns/graphics; dates as `Mon YYYY – Mon YYYY`; one page per
  ~10 years.
- **Safety.** Nothing is sent without `confirm: true`; the preview is the exact payload;
  duplicate sends within 24 h need `resend: true`; `ingest`/`embed` upload to Hirebase only
  with `consent_upload: true`; every external call is a declared dependency call, so keys
  and allowlists stay in the dependencies. The plugin's own `/data` is local.

**Why.** The job hunt is a workflow across three independent providers; putting it in a
combo plugin keeps Hirebase, Atomic Mail and Jev standalone and reusable, and lets the
workflow change without touching them. The deterministic tools + skill split matches how
MCP works: the agent conducts the conversation and writes prose; the plugin persists,
validates, composes and attributes cost.

**Cost.** Six tools, one more plugin to build/ship and one skill rename (Hirebase
`jobs` → `hirebase`, breaking that skill name; the short URI `skill://jobs/SKILL.md` now
uniquely names the combo skill); a `hirebase_insights` contacts task type that must be
verified live; a workflow that can spend Hirebase allowance and sends email (confirmation
and duplicates rules); jev data exposure is documented in the skill.

**Refs.** D130, D139, D148, D149, D150, D147; `crates/provider-jobs/*`;
`crates/provider-hirebase/SKILL.md`; `skills/jobs/SKILL.md`; `spec/data-shapes.md` §9;
`spec/security.md`; `docs/keys-needed.md`.

**Tests.** Unit: profile merge/validate/missing/next_question; resume anti-slop checks
(banned phrase, first person, long bullet, MISSING, no metric); find_companies grouping and
filter mapping to hirebase args; contacts polling and `pending`/`task_id` resume;
match request envelope (score + noul per job, ranking); send preview without `confirm`,
send with `confirm` via a stub dependency, duplicate detection and `resend`; atomic
`/data` writes. Integration: install `jobs` against loopback GitHub stub pulls the three
dependencies, call `jobs_profile {}` (conformance first-entry call passes), nested
attempts recorded on the same request. Live smoke (dev-vault keys, low cost):
`jobs_profile get`, `jobs_find_companies estimate:true` (free), optionally one
`hirebase_embed_resume` ($0.002) or one jev `jobs_match` call (< $0.001), and one
Atomic Mail self-send through `jobs_send_resume` with `confirm:true` (free).

---

---

## D152 — Distribution: public repository, release assets, `install.sh`, GitHub ids as `[plugins] default`, GitHub token and the v0.1.0 tag

*2026-12-24*

**Decision.**

- **Repository public.** `aimlapi/atomic-router` becomes public at `v0.1.0` (Apache-2.0,
  community files and branch protection already in place; secret scan clean — no secrets
  in git history). Public makes unauthenticated `raw.githubusercontent.com` and release
  asset downloads work (private repositories need a token for both). Optional token
  support covers private forks (below).
- **Release assets per tag** (`v*`) — the 8 plugin wasms (`atomic_router_provider_aimlapi.wasm`,
  `_openrouter.wasm`, `_fal.wasm`, `_monid.wasm`, `_hirebase.wasm`,
  `_atomic_mail.wasm`, `_jev.wasm`, `_jobs.wasm`), the router binaries
  (`atomic-router-x86_64-unknown-linux-gnu.tar.gz`, `atomic-router-x86_64-apple-darwin.tar.gz`,
  `atomic-router-aarch64-apple-darwin.tar.gz`; the release matrix already builds the linux
  and both macos targets), `install.sh` (a copy of the repo-root script) and `SHA256SUMS`
  (sha256 of every other uploaded asset). `.github/workflows/release.yml` gains the three
  new wasm builds/uploads, copies `install.sh` into `dist`, generates `SHA256SUMS` in the
  `release` job before `gh release create/upload` (a `--clobber` re-upload regenerates it).
- **`[plugins] default` lists shipped plugins by GitHub id, not local paths.** Exact
  default in `config/default.toml` and the embedded `DEFAULT_CONFIG`:

  ```toml
  [plugins]
  default = [
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_aimlapi.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_openrouter.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_fal.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_monid.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_hirebase.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_atomic_mail.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_jev.wasm",
    "github:aimlapi/atomic-router:v0.1.0:atomic_router_provider_jobs.wasm",
  ]
  ```

  `jobs` resolves its three dependencies transitively (D148), so listing only it also
  works; the full list keeps each provider visible in `admin_plugins_list`. Local-path
  install (`/abs/file.wasm`) is for developing/testing your own plugin only (README, docs
  skills). A default install has no keys: dynamic `sync()` is a no-op without required
  settings, so boot stays fast; setting a key makes the background sync (≤
  `catalog_check_interval_s`) or `admin_plugins_refresh` populate the catalog.
- **`install.sh` contract** (repo root; POSIX `sh`, `set -eu`, pipe-safe):
  - One-liner: `curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh`
    (also served at `https://github.com/aimlapi/atomic-router/releases/latest/download/install.sh`).
  - Env: `ATOMIC_ROUTER_VERSION` (a tag; default latest via the
    `releases/latest/download/<asset>` URL), `ATOMIC_ROUTER_INSTALL_DIR` (default
    `$HOME/.local/bin`), `ATOMIC_ROUTER_GITHUB_TOKEN` (private forks; sent as
    `Authorization: Bearer` to `github.com`).
  - Detects `uname -s` (`Linux` → `x86_64-unknown-linux-gnu`; `Darwin` → `x86_64` or
    `arm64` `apple-darwin`) and `uname -m`; anything else exits 1 with the supported list
    (Windows → WSL). Downloads the tarball and `SHA256SUMS` for the version, verifies with
    `sha256sum` or `shasum -a 256` (fail closed on missing tool or mismatch), extracts to a
    temp dir and installs `atomic-router` (`install -m 0755`, atomic replace, no sudo;
    unwritable dir → error naming `ATOMIC_ROUTER_INSTALL_DIR`), checks
    `atomic-router --version` (new `--version` flag, the binary's second option besides
    `--config`/`rotate-admin-token`), and prints next steps: how to start (writes
    `~/.atomic-router/config.toml`), the admin UI URL and `admin.token` path, the MCP URL,
    `docs/keys-needed.md` for keys, and the bundled skills' URI
    (`skill://router/atomic-router/SKILL.md`). Idempotent; prints the installed version and
    path.
- **GitHub token support.** `ATOMIC_ROUTER_GITHUB_TOKEN` is read by every GitHub fetch
  (`control::fetch_plugin`, boot `fetch_default_asset`, the D148 latest-release lookup)
  and sent as `Authorization: Bearer <token>` to the GitHub base origin only; reqwest drops
  it on the cross-host redirect to the signed asset URL. Without the token a private
  repo's asset download answers 404: the `install_failed` (`stage = "fetch"`) message
  keeps the URL and status and adds "repository may be private — set
  ATOMIC_ROUTER_GITHUB_TOKEN"; 401/403 likewise. Public repositories need no token.
  `ATOMIC_ROUTER_GITHUB_BASE_URL` stays for tests.
- **Version / tag plan.** Do not tag before the implementation wave lands and the full CI
  gate is green. Commit the v0.1.0 default list above first, then tag `v0.1.0` (contract
  0.2.0, 8 plugins, 4 bundled skills); if a staging checkpoint is useful, `v0.1.0-rc.N` and
  the final tag later (releases are additive; the default list pin moves in a normal
  commit before each tag). Plugin and binary share the tag; the WIT contract version is
  independent (D57/D84).
- **Install test plan.** (1) Script unit: `shellcheck` in CI; a loopback HTTP test of the
  URL/version resolution and checksum verification with a fixture `SHA256SUMS`. (2)
  Acceptance against a real release after the tag: in a clean temp `HOME`,
  `curl … | sh` from the public repo installs the binary; `atomic-router --version`;
  boot with a temp config; `/healthz`, `/readyz`; `admin_plugins_list` shows 8 default
  plugins `active` (no keys, dynamic catalogs empty); set one key and see the catalog
  sync; MCP `tools/list`/`skills/list` return the bundled skills. (3) Private-fork
  variant with `ATOMIC_ROUTER_GITHUB_TOKEN` and a tokenless failure that names the env var.
- **Verification and docs updates (same wave).** `spec/implementation-plan.md` workspace
  layout and file manifest add `provider-atomic-mail`, `provider-jev`, `provider-jobs`,
  `test-dep-plugin` (26 workspace members), the verification sequence adds their wasm
  builds (`wasm32-wasip2`, 10 wasm steps incl. `test-dep-plugin`) and host unit tests
  (`cargo test -p atomic-router-provider-atomic-mail --lib`, `-provider-jev`,
  `-provider-jobs`), and every host-command `--exclude` list (AGENTS.md, CONTRIBUTING.md,
  `.github/workflows/ci.yml`, `spec/implementation-plan.md`) gains the new guest crates;
  `workspace_deps.rs` `ALLOWED` and the count assertion (26). `docs/keys-needed.md` adds
  the obtained `ATOMIC_MAIL_API_KEY` (hosted MCP inbox API key; the send channel — Resend
  / SMTP / ATS APIs become alternatives) and `JEV_API_KEY` (System One), and notes the
  Free-plan allowances already listed. `README.md` gains the one-liner, the 8-plugin
  table and the skills list; `llms.txt`, `CONTRIBUTING.md`, `.github/ISSUE_TEMPLATE/plugin.yml`
  move to 0.2.0.

**Why.** Plugins that live by GitHub id are only installable by users without a clone or
local wasm paths; a public repo plus release assets plus a checksum-verifying installer is
the shortest path from "curl this" to "MCP with 8 plugins". Private forks keep working
through one env var. Pinning the default list in the embedded config makes a fresh
`~/.atomic-router` come up complete.

**Cost.** Every public release publishes the wasm assets and hashes; the installer needs
network and SHA tooling; the default list is pinned to a tag (a new release means bumping
the list); the public repo exposes the full spec and ADR history (already intended); the
binary gains `--version`.

**Refs.** D43, D77, D82, D99, D109, D134, D136, D140, D147, D148, D149, D150, D151;
`install.sh`; `.github/workflows/{release,ci}.yml`; `config/default.toml`;
`crates/config/src/{schema.rs,bootstrap.rs}`; `crates/atomic-router/src/{lib.rs,main.rs}`;
`crates/control/src/plugins.rs`; `crates/shared/src/naming.rs`;
`spec/implementation-plan.md`; `docs/keys-needed.md`; `AGENTS.md`; `CONTRIBUTING.md`;
`README.md`; `llms.txt`; `.github/ISSUE_TEMPLATE/plugin.yml`.

**Tests.** Config default list validation and boot default install through the loopback
GitHub stub (8 ids; jobs pulls deps; already-installed skipped); token env sent to the
stub's `/releases/download` and `/releases/latest` and absent without it; 404 message
mentions `ATOMIC_ROUTER_GITHUB_TOKEN`; `install.sh` fixture test (checksum, OS/arch
mapping, version env, install dir env); `--version` prints `atomic-router 0.1.0`;
release-workflow dry run via `workflow_dispatch` lists the 10 assets + `SHA256SUMS`.

---

---

## D153 — Documentation as bundled skills: four router skills, a size budget, README slimmed

*2026-12-24*

**Decision.** The user docs ship inside the binary as router-bundled skills (owner
`router`), served by the MCP Skills extension (`skills/list`, `skills/get`,
`resources/read`), so an agent connected to the router can read how to install, configure
and use it without the network or a repository checkout. Four bundled skills:

| skill | covers |
| --- | --- |
| `atomic-router` | what it is and enables; listeners; quickstart (data plane, MCP connect with the `Accept` header, `/v1/models`); models, tools, media, `search_tool`; skills; admin API/UI; budgets, costs and records; troubleshooting and error envelopes. |
| `atomic-router-plugins` | operator view: GitHub ids (`github:org/repo:tag:asset`) vs local `.wasm` dev; `[plugins] default`; dynamic catalogs, `sync`, `catalog_ttl_s`, sync time/errors, `admin_plugins_refresh`; dependencies and combo plugins; settings per plugin; removing with dependents (`force`); the three sync triggers. |
| `atomic-router-security` | caveats and risks: `/mcp` is any-key and exposes `admin_*`; loopback by default; secret settings, `reveal` gate, 0600 state; sandbox (wasm, `/data`, host allowlists, CPU/memory); what leaves the machine per plugin (Hirebase uploads of resume text/files; Jev receives resume + job text; Atomic Mail sends email; fal prompts; aimlapi/openrouter/monid requests); confirmation-before-send rule; budget and rate limits; unsigned plugins; links to `spec/security.md`. |
| `add-a-plugin` | authoring, contract `atomic-router:provider@0.2.0`: WIT world, `describe`/`install`/`sync`/`invoke`, the **dynamic-catalog best practice** (D147), dependencies + `call-plugin` (D148), payload envelopes, registered names, install/config, conformance kit, ship checklist. |

- **Budget.** Total embedded bundled-skill bytes ≤ 40 KiB (40,960 bytes), checked by a
  unit test in `crates/mcp/src/skills.rs`; today's two skills are 18.1 KiB, the target is
  ~30–36 KiB. Each skill stays one `SKILL.md` (no extra files); frontmatter `name` +
  `description` unchanged in shape; `skills/list` returns 4 skills; the MCP `instructions`
  and the default system prompt (D129) name all four plus `search_tool` and the skills
  URIs.
- **Plugin skills stay plugin-owned.** `jobs` moves to the `jobs` combo plugin (D151);
  the Hirebase plugin's skill is renamed `hirebase` (tool reference + meters/costs);
  `monid` and the new `atomic-mail` stay with their plugins. No two owners share a skill
  name, so every short `skill://<skill>/SKILL.md` URI is unambiguous.
- **README slims, it does not vanish.** Keep: the pitch, the one-liner install, a 60-second
  quickstart, the 8-plugin table (name, what it does, key setting, dynamic catalog),
  architecture-at-a-glance pointers, contributing/license. Move into `atomic-router`
  (usage, MCP details, keys/settings how-to, costs/records), `atomic-router-plugins`
  (install/update/remove, catalogs, dependencies, local dev), `atomic-router-security`
  (caveats/risks/data flows). README links each bundled skill by `skill://router/<name>/SKILL.md`.
  `llms.txt` lists the four skills. The full spec/ADR links stay in `docs/` and README.
- **Offline and versioned.** Skills are embedded (`include_str!`), so they match the binary
  version and work without GitHub; docs that must not go stale (WIT, SQLite DDL, admin
  ops) live in the repo under `docs/`/`spec/`, which the skills link to, while the skills
  carry the operational how-to.

**Why.** The person asked for docs reachable from the router itself and for the
dynamic-catalog rule to be the plugin-creation best practice. Bundling them as skills
reaches every agent that connects over MCP, needs no hosting, and keeps the README from
carrying details that change per release (D147/D148/D149 changes).

**Cost.** ~30–40 KiB embedded in the binary; four skills to keep true with each change
(they are part of the docs-truth rule); the `instructions`/system-prompt strings change
(tests updated); `add-a-plugin` grows with the 0.2.0 contract; skill content is English
only.

**Refs.** D41, D47, D65, D104, D129, D137, D147, D148, D151, D152; `skills/*/SKILL.md`;
`crates/mcp/src/skills.rs`; `crates/mcp/src/server.rs`; `README.md`; `llms.txt`;
`spec/L3-flows/mcp-skills.md`; `spec/data-shapes.md` §7.

**Tests.** `skills.rs`: bundled count 4, URIs/frontmatter, total byte budget ≤ 40 KiB,
unique skill names across bundled + fixture plugin skills; `skills/list` MCP response
includes the four; `instructions` contains all four names and `search_tool`; default
system prompt mentions the four skills (or the overview skill + search_tool).

---

---

## D154 — Contract 0.2.0 host core: caps, validation, migration 0004, sync loop, token helper and conformance (Stream 1 of D147/D148)

*2026-12-24*

**Decision.** Implements the host half of D147 and the contract-side half of D148.

- **WIT and host.** `wit/provider.wit` is the D147/D148 text verbatim; `provider-host`
  `CONTRACT = "atomic-router:provider@0.2.0"`, `descriptor_to_json` emits `dependencies`
  and `catalog_ttl_s`, `HostConfig.sync_ms` bounds a new `ProviderHost::sync()` (same
  shape as `install()`, returns `ok(())` for `ok(sync-report)`). `call-plugin` is a stub
  `HostWithStore` method returning `{400, dependency_not_declared}` until D162; `host_api.rs`
  is otherwise untouched.
- **Validation (`shared::validate`).** `MAX_MODELS = MAX_ENTRIES = 8192`,
  `MAX_DESCRIPTOR_BYTES = 16 MiB` (serialized descriptor JSON), `catalog_ttl_s` integer
  `0..=2_592_000`, `dependencies` ≤ 16 syntactic ids (`github:<org>/<repo>:<tag>:<asset>`,
  `github:<org>/<repo>:<asset>`, `local:<stem>`), unique, and not equal to the declaring
  plugin's own key; both fields are required in the descriptor JSON view. Cycle detection
  across the installed graph is left to the install/refresh graph check in D162+.
- **Store.** `0004_dynamic_catalogs_dependencies.sql` adds `plugins.dependencies`,
  `catalog_ttl_s`, `synced_at`, `sync_error`; `PluginRow` round-trips them;
  `set_plugin_synced` / `set_plugin_sync_error` / `reset_plugin_synced` update sync state
  without touching the catalog; the catalog-wide `mcp_name` check is one owner-map scan
  (`entry_mcp_name_owners`) instead of a per-entry probe.
- **Catalog and boot.** `apply_descriptor` is the single describe→validate→replace ingest
  (replacement semantics unchanged, metadata fields updated from the descriptor).
  `sync_and_ingest` runs `sync()` → `describe()` → ingest and on any failure keeps the
  previous catalog and `status = active`, records `sync_error`, and returns the message.
  `spawn_catalog_sync_loop` runs one pass after the readiness line then every
  `catalog_check_interval_s` (0 disables), sharing the control lifecycle mutex and the
  per-plugin lock (single flight), logging WARN on failure. Boot uses a describe-only
  `Control::describe_plugin`; `refresh_dependencies_stub` is the no-op boot dependency
  repair seam for D162+. Install (`install_source` and boot `install_bytes`) runs
  `sync_and_ingest` after a successful hook when `catalog_ttl_s > 0`.
- **Config and merge.** `config/default.toml` and `Config::default()` carry the 8 shipped
  GitHub ids at `v0.1.0`, `sync_ms = 180000`, `catalog_check_interval_s = 60`,
  `[tools] merge = "matching"`, `merge_max = 64` (0..=1024); validation names each key.
  `translation::merge_catalog_tools_with_mode` takes `merge_max` and caps merged entries
  after filtering in `mcp_name` order; `IngressConfig.tools_merge_max` carries it and
  `prompt_breakdown.merged_tools` already measures the capped merge.
- **Conformance and fixtures.** `matrix.rs` moves to 0.2.0 and adds a `sync` smoke check
  (empty settings snapshot → keyless no-op `ok` for dynamic plugins); `DependencyMap` +
  `run_with_dependencies(path, budgets, deps)` is the plumbing D162+ fills, and
  `run_network_plugins.rs` passes the `jobs` dependency paths. `incompatible.wasm` is
  rebuilt from the 0.1.0 WIT with the 0.2.0 contract string (type-check branch, stored
  contract `""`). `test-plugin` gains feature `dynamic` (`catalog_ttl_s = 3600`, settings
  `catalog_json`/`sync_behavior`, atomic `/data/catalog.json` snapshot written by `sync()`,
  snapshot entries appended by `describe()`); `p11` builds it on demand into
  `target/dynamic` unless `ATOMIC_ROUTER_TEST_DYNAMIC_PLUGIN` is set.
- **Existing tests adapted.** Contract strings move to 0.2.0; default merge expectations
  (`p2`, `p3`, `p9`) either set `merge = "all"` explicitly or match request words; the
  incompatible-fixture assertions expect `contract = ""`; user_version moves to 4; harness
  configs default `[plugins] default = []`.

**Refs.** D147, D148, D149, D152; `wit/provider.wit`; `crates/provider-host/src/*`;
`crates/shared/src/validate.rs`; `crates/store/**`; `crates/catalog/**`;
`crates/control/src/{lib,plugins,settings}.rs`; `crates/atomic-router/src/lib.rs`;
`crates/translation/src/tools.rs`; `crates/ingress/src/{lib,tool_loop}.rs`;
`crates/config/src/schema.rs`; `config/default.toml`; `crates/conformance/**`;
`crates/test-plugin/src/lib.rs`; `crates/atomic-router/tests/p11_dynamic_catalogs.rs`.

**Tests.** `p11_dynamic_catalogs.rs` (7 tests: install/refresh sync and removed entries,
keyless no-op then background TTL sync, sync failure keeps snapshot and sets
`sync_error`, GitHub token/latest helper/404 hint, empty price rules → `null` pricing,
merge default/cap, migration 0004 from 0003); unit tests in `shared`, `config`,
`translation`, `store`, `catalog`, `provider-host`; conformance kit on `test-plugin`.

---

## D155 — Dynamic sync trigger details, merge cap counting and token scope (Stream 1 completion)

*2026-12-24*

**Decision.** Details left open by D147/D148/D152, fixed during implementation.

- **Setting changes mark the catalog due.** `admin_settings_set` on a plugin with
  `catalog_ttl_s > 0` sets `synced_at = 0` so the next `catalog_sync_loop` tick (≤
  `catalog_check_interval_s`) re-syncs; this is how setting a key after a keyless default
  install gets entries populated (D149/D152). A keyless `sync()` no-op still returns `ok`
  and records `synced_at = now` per D147; failure leaves `synced_at` unchanged (0 after
  install → the loop retries each tick).
- **Install / refresh outcomes.** Install (`admin_plugins_install`, boot defaults) calls
  `sync_and_ingest` after the hook; a sync, post-sync describe or validation failure
  records `sync_error`, keeps the pre-sync catalog and leaves the plugin `active` (install
  succeeds). Admin refresh applies the pre-sync describe first (active, clears
  `sync_error`), then for `catalog_ttl_s > 0` syncs and re-ingests; sync or post-sync
  failure records `sync_error`, keeps the catalog and returns 200 `Plugin` with
  `status = active`; a pre-sync describe trap/timeout/validation keeps D109 semantics.
  The background loop never changes `status`.
- **Merge cap counting.** `merge_max` counts catalog entries actually merged (after
  skipping entries already shadowed by client-declared tools), in `mcp_name` ascending
  order, for both `all` and `matching`; `0` is uncapped.
- **GitHub token scope and latest tag.** `github_fetch` follows redirects manually (≤ 10)
  and attaches `Authorization: Bearer <ATOMIC_ROUTER_GITHUB_TOKEN>` only when the request
  origin equals the `ATOMIC_ROUTER_GITHUB_BASE_URL` origin, so the signed asset redirect
  never sees the token; `github_latest_tag` reads the tag from the final
  `/releases/tag/<tag>` URL; 401/403/404 messages keep URL and status and name
  `ATOMIC_ROUTER_GITHUB_TOKEN`. Boot `fetch_default_asset` shares the helper.
- **Doc touch.** `spec/data-shapes.md` and `spec/provider-contract.md` note the
  `synced_at = 0` reset on setting changes.

**Refs.** D147, D148, D149, D152; `crates/control/src/{plugins,settings}.rs`;
`crates/catalog/src/refresh.rs`; `crates/translation/src/tools.rs`; `spec/data-shapes.md`
§§1, 2, 6; `spec/provider-contract.md`.

**Tests.** Covered by the D154 tests (`p11_dynamic_catalogs.rs`, `settings_set` reset +
background tick, refresh failure active semantics, merge cap).

---

## D169 — `install.sh` and `--version` details (Stream 8 of D152)

*2026-12-24*

**Decision.** Details left open by D152's `install.sh` contract, fixed during
implementation.

- **URLs.** Default (no `ATOMIC_ROUTER_VERSION`):
  `https://github.com/aimlapi/atomic-router/releases/latest/download/<asset>` and
  `.../latest/download/SHA256SUMS`. Pinned: the value is used verbatim as the tag in
  `https://github.com/aimlapi/atomic-router/releases/download/<tag>/<asset>` and
  `.../<tag>/SHA256SUMS` (no `v` normalization). Asset names are
  `atomic-router-<target>.tar.gz`; target map: Linux `x86_64`/`amd64` →
  `x86_64-unknown-linux-gnu`; Darwin `arm64`/`aarch64` → `aarch64-apple-darwin`,
  `x86_64` → `x86_64-apple-darwin`; anything else exits 1 naming the supported list,
  with a WSL hint for `MINGW*`/`MSYS*`/`CYGWIN*`/`Windows_NT`.
- **Checksums fail closed before touching the install dir.** `SHA256SUMS` is parsed by
  exact filename match (`awk` field 2, tolerating a `*` binary-mode prefix) and compared
  lowercase; a missing entry, a missing `sha256sum`/`shasum`, or a mismatch exits 1
  with `install.sh: error: …` (mismatch prints expected and actual). No download is
  extracted or installed on failure.
- **Atomic install.** `install -m 0755` stages `.atomic-router.install.$$` in the target
  directory and `mv -f` renames it over `atomic-router`; no `sudo`. Any `mkdir`/`install`/
  `mv` failure exits 1 naming `ATOMIC_ROUTER_INSTALL_DIR`. `atomic-router --version` must
  succeed and print a non-empty line, which is reported as
  `Installed <version output> to <path>`; the next-steps block names
  `~/.atomic-router/config.toml`, `http://127.0.0.1:8789/`,
  `~/.atomic-router/admin.token`, `http://127.0.0.1:8788/mcp`,
  `docs/keys-needed.md` and `skill://router/atomic-router/SKILL.md` (plus a PATH note
  when the install dir is not on `PATH`).
- **Token.** `ATOMIC_ROUTER_GITHUB_TOKEN` is sent only as
  `Authorization: Bearer <token>` on the github.com download requests; the script uses
  plain `curl -L` (never `--location-trusted`), so curl drops the header on a cross-host
  redirect to the signed asset URL.
- **Test seam.** The installer adds no env var beyond D152's three: the fixture test
  redirects `https://github.com/...` to a loopback release stub through a `curl` PATH
  shim (still the real curl) and drives `uname` through a `uname` PATH shim, piping
  `install.sh` to `sh` on stdin (`curl | sh`-safe).
- **`--version`.** Already provided by clap's `version`; `main.rs` states
  `version = env!("CARGO_PKG_VERSION")` explicitly and a unit test pins the
  `atomic-router <CARGO_PKG_VERSION>` output; `p13_distribution.rs` asserts it on the
  built binary. `spec/data-shapes.md` §2 notes the flag.

**Refs.** D152; `install.sh`; `crates/atomic-router/src/main.rs`;
`crates/atomic-router/tests/p13_distribution.rs`; `spec/data-shapes.md` §2.

**Tests.** `cargo test -p atomic-router --test p13_distribution` (9 tests: `--version`;
latest default `~/.local/bin` install with SHA256SUMS verification, next steps,
idempotent re-run and no auth header; pinned tag with Linux/Darwin x86_64/Darwin arm64
asset selection and bearer header; checksum mismatch; missing checksum entry; missing
sha tool; unsupported platform + WSL hint; unwritable install dir naming
`ATOMIC_ROUTER_INSTALL_DIR`; HTTP 404 download failure) and the `main.rs` unit test.
`shellcheck install.sh` is clean (0.11.0).

---

## D170 — Release pipeline: eight wasm assets, both macOS binaries, `SHA256SUMS`, dry run and CI shellcheck (Stream 8 of D152)

*2026-12-24*

**Decision.** Implements D152's release and CI changes.

- **Wasm job.** Builds and uploads all eight provider wasms: the five existing plus
  `atomic_router_provider_atomic_mail.wasm`, `..._jev.wasm`, `..._jobs.wasm`.
- **Binary job.** Explicit target matrix so every D152 asset is produced:
  `ubuntu-latest` → `x86_64-unknown-linux-gnu`, `macos-latest` →
  `aarch64-apple-darwin`, `macos-13` → `x86_64-apple-darwin`; each runs
  `cargo build --release --target <target> -p atomic-router` and tars
  `target/<target>/release/atomic-router` as
  `atomic-router-<target>.tar.gz`. (Previously only one macOS asset depended on the
  runner architecture.)
- **Release job.** Checks out the repo, downloads all artifacts into `dist`, copies
  `install.sh` to `dist/install.sh`, deletes any stale `dist/SHA256SUMS`, regenerates it
  with `sha256sum` over every other file in `LC_ALL=C` glob order, lists `dist`, then on
  a tag runs `gh release create` or `gh release upload --clobber` with `dist/*` (the
  regenerated `SHA256SUMS` is clobbered with the rest). On `workflow_dispatch` the job
  runs as a dry run: it prints the file list and `SHA256SUMS` and skips create/upload.
  A release therefore carries 12 hashed files (8 wasms + 3 binaries + `install.sh`) plus
  `SHA256SUMS`.
- **CI.** `ci.yml` runs `shellcheck install.sh` (installs shellcheck via apt when the
  runner lacks it), builds the ten wasm steps of the AGENTS.md verification sequence
  (adds `atomic-mail`, `jev`, `jobs`, `test-dep-plugin`) and runs the seven provider
  host-target unit-test lines (adds `atomic-mail`, `jev`, `jobs`).

**Refs.** D152; `.github/workflows/release.yml`; `.github/workflows/ci.yml`.

**Tests.** `shellcheck install.sh`; `cargo test -p atomic-router --test p13_distribution`;
the `workflow_dispatch` dry run lists the 13 release files; the tag acceptance run
happens in the final integration stream.

---

## D165 — `provider-atomic-mail` MCP client, snapshot and invoke details (Stream 4 of D149)

*2026-12-24*

**Decision.** Details left open by D149, fixed during implementation of
`crates/provider-atomic-mail`.

- **Client seam and request sequence.** The MCP JSON-RPC 2.0 client is a `Transport` trait
  with one production impl over `host-api.http-fetch` and a scripted mock in unit tests;
  every RPC is a stateless `POST` with `authorization: Bearer <api_key>`,
  `content-type: application/json`, `accept: application/json, text/event-stream` (no
  `mcp-session-id`). A sequence numbers its JSON-RPC `id`s from 1: `initialize` (params
  `protocolVersion` `2025-06-18`, `capabilities: {}`, `clientInfo` name
  `atomic-router-provider-atomic-mail` + crate version) is `id = 1`; `tools/list` pages
  and `tools/call` continue from 2. Response parsing selects by `content-type`:
  `application/json` (one JSON-RPC object, or a batch array holding the matching id) or
  `text/event-stream` (per-event `data:` lines joined with `\n`, comments/keep-alives
  ignored, the object whose `id` matches wins; number or string id accepted). A missing
  or mismatched id is `provider-error{502, "upstream_error"}`; a JSON-RPC `error` maps to
  `{502, "upstream_error", "MCP error <code>: <message>"}`; `error.string`/unstructured
  uses its text. Non-2xx HTTP responses keep the upstream status, take `code` from
  `error.code`/`error` string/`code` (else `default_error_code(status)`) and the message
  from `error.message`/`message`/`detail` (else the body); transport errors map
  `timeout` → `{504, "timeout"}`, else `{502, "upstream_error"}`. Messages are truncated
  at 2048 chars (`…`).
- **`tools/list` pagination.** `cursor` (`nextCursor`, non-empty string) pages up to 10
  pages; when a cursor remains after page 10 the partial list is returned and a WARN is
  logged. Tools without a non-empty `name` are skipped; duplicate names keep the first.
  `inputSchema` is kept only when it is an object (else
  `{"type":"object","additionalProperties":true}`); `outputSchema` is kept only when it
  is an object.
- **Snapshot.** `/data/catalog.json` is `{"version": 1, "tools": [ToolRecord]}` with the
  normalized fields `name`, `description`, `input_schema`, `output_schema`; write is
  temp (`catalog.json.tmp`) + rename and a write failure fails `sync()` (500 `internal`),
  so the host keeps the previous snapshot and records `sync_error`. A missing, malformed
  or foreign-version snapshot yields the empty catalog (`describe()` has no entries).
  `sync()` with `api_key` unset returns `ok` with no network and leaves the snapshot; a
  keyed sync with an empty tool list still writes the empty snapshot (replacing gone
  entries).
- **Invoke.** Missing `api_key` returns `provider-error{400, "missing_setting",
  "api_key"}` — the same module-side code as the other provider modules, which the
  router maps to `configuration_error` 400. Unknown entry checks: the entry must be
  `mail_<tool>` with a non-empty tool name; when a non-empty snapshot is present the tool
  must be in it (a keyless/no-snapshot invocation checks the format only) — otherwise
  `{400, "invalid_request"}`. Non-`tool` surfaces → `{400, "unsupported_surface"}`; a
  payload without `schema = atomic-router.opaque.request/v1` or with non-object
  `arguments` → `{400, "invalid_request"}`; absent/null `arguments` is `{}`. The
  `tools/call` result `content` is passed verbatim (absent/null → `[]`, non-array →
  `{502, "upstream_error"}`), `isError` is `false` when absent, and usage is always
  `{"measures": {"calls": 1}}` with no `usd`.
- **Skill path.** The bundled skill lives at `skills/atomic-mail/SKILL.md` (repo-root
  `skills/`, D149 refs) and is embedded with `include_str!`; the implementation-plan
  manifest line is corrected accordingly.

**Refs.** D147, D149, D67, D81, D90; `crates/provider-atomic-mail/{src/{lib,mcp,catalog}.rs}`;
`skills/atomic-mail/SKILL.md`; `spec/provider-contract.md` §§tool/media, validation.

**Tests.** `cargo test -p atomic-router-provider-atomic-mail --lib` — JSON-RPC
build/parse (JSON + SSE, id matching, JSON-RPC error → provider error, HTTP error
mapping and truncation), paginated `tools/list` + 10-page cap, schema fallback, snapshot
round-trip/atomicity/tolerance, keyless sync no-op, keyed sync write, sync failure keeps
the snapshot, `isError` → `is_error`, entry naming/ordering/tags/price, opaque invoke
mapping and rejections, descriptor and skill contents.

---

## D166 — `provider-atomic-mail` live smoke record (Stream 4 of D149)

*2026-12-24*

**Result.** Live smoke against `https://mcp.atomicmail.ai/mcp` with the dev-vault
`ATOMIC_MAIL_API_KEY` (never committed), on a temporary `atomic-router` instance (fresh
temp managed dir/database, ephemeral loopback ports, `plugins.default = []`,
`catalog_check_interval_s = 0`), with the locally built `atomic_router_provider_atomic_mail.wasm`:

- `POST /api/v1/admin/plugins` (local wasm, `settings.api_key`) → 200 `active`,
  `catalog_ttl_s = 86400`, install-time `sync()` populated the snapshot
  (`/data/catalog.json` version 1, 14 tools), `sync_error = null`; admin `tools` listed
  14 `mail_*` entries (all `kind = tool`, price `calls` 0.0 USD per 1).
  `POST …/plugins/local%3Aatomic_router_provider_atomic_mail/refresh` → 200 `active`,
  `sync_error = null`.
- MCP `tools/call` `mail_help` → ok (overview text); `mail_list_agents` → `test-agent@atomicmail.ai`;
  `mail_read_inbox` → ok (1 welcome message, free); `mail_read_message` → ok (free).
- One self-send: `mail_send_email` to `test-agent@atomicmail.ai` (subject
  "atomic-router provider-atomic-mail smoke test") → `{"status":"sent",
  "message_id":"Mfca3455c9102cac4a6bd431e"}` (`isError: false`); the inbox then held 2
  messages (self-send copy `M23933c7ac2127f4d0a0d3d30`).
- Records: all six attempts `status = ok`, `usage = {"measures":{"calls":1}}`,
  `cost_usd = 0.0` — total cost **$0.00** (free per call; uses 1 of the 100 messages/day
  inbox quota).
- Conformance kit on the keyless wasm: `golden_fixtures`, `describe`, `contract`,
  `descriptor`, `sync` (3 ms, budget 180000 ms), `install`, `budgets` ok;
  `chat_stream`/`opaque_tool_call`/`error_return` skipped (no entries without a key —
  the kit's empty-catalog behaviour). The keyed catalog path is covered by the live smoke
  and the crate's unit tests.

**Refs.** D149, D147, D165; `crates/provider-atomic-mail/*`;
`target/wasm32-wasip2/release/atomic_router_provider_atomic_mail.wasm`.

---

## D167 — `provider-jev` implementation: System One request/response mapping, assets, errors, catalog and pricing (Stream 5, D150)

*2026-12-24*

**Decision.** `crates/provider-jev` implements D150 against
`https://api.typesafe.ai` (`POST /v1/systemone`, `GET /v1/models`; `base_url` is the
origin, default `https://api.typesafe.ai`).

- **Request mapping.** Questions become `questions[id] = {type, instructions: prompt,
  criteria?}`: `choice` (default when `type` is omitted or null) maps
  `options[{value, description?}]` to `criteria[value] = description ?? null` — the same
  mapping as aimlapi's decision module for the pre-D150 shape; `noul` passes an optional
  `criteria` object with only `true`/`false` keys (string/JSON values) and omits it when
  absent/null; `score` requires an ordered `criteria` array of 1–10 string/JSON values;
  `box` sends `{type, instructions}` only. `state` (string/object/array) passes through,
  omitted when null; duplicate question ids, missing ids/prompts/options, unknown types,
  bad criteria and bad state/asset shapes are 400 `invalid_request`.
- **Assets and the Danger-Zone header.** Top-level `assets[placeholder] = {mime:
  "image/png"|"image/jpeg", data_base64}` maps to `assets[placeholder] = {type: "image",
  format: "png"|"jpg", data_base64}`; unknown mime/missing data → 400 `invalid_request`.
  Whenever the request carries any asset the module sends `TypeSafe-Danger-Zone-Images:
  true` (the OpenAPI requires it for assets **and** box questions), and it also sends it
  for a box question without assets. Unknown top-level client fields in
  `normalized.extensions` are forwarded to the upstream body; mapped fields win (D103).
- **Response mapping.** `answers[id]` maps by `type`: `choice` → `choice`,
  `confidence`, `probabilities` (defaults null/0.0/{} like aimlapi); `noul` → `noul`;
  `score` → `score`, `confidence`, `legend`, `probabilities`; `box` → `box`,
  `confidence` (nullable, as the OpenAPI returns it). Missing `answers`, missing/unknown
  answer type or malformed answers are 502 `upstream_error`. `usage` is exactly
  `{input_tokens, output_tokens, cached_input_tokens: 0, measures: {requests: 1}}`.
- **Errors.** HTTP 400/422 → `provider-error{400, "invalid_request", detail}` (string
  `detail`; FastAPI validation arrays as `loc: msg; …`; object serialized); 401/403 →
  `{401, "unauthorized"}`; 429 → `{429, "rate_limited"}`; other non-2xx →
  `{502, "upstream_error", bounded body}` (500 chars); transport failure →
  `{502, "upstream_error"}`; missing/blank key → `provider-error{400, "missing_setting",
  "api_key"}` (the router's `configuration_error`, data-shapes §4). `install()` validates
  `api_key` non-empty when set and `base_url` as an http(s) URL, and warns when the key is
  unset. `invoke()` rejects surfaces other than `decision` with 400 `invalid_request`.
- **Catalog and sync.** `describe()` returns the static baseline `jev-1.16.0`,
  `jev-1.14.0`, `jev-1.13.0` followed by the `/data/catalog.json` snapshot's live names
  (deduplicated, sorted) — keyless/no-snapshot describe never uses the network.
  `catalog_ttl_s = 86400`; the snapshot is JSON
  `{"schema":"atomic-router.jev.catalog/v1","models":[{name, description, release_date}]}`,
  written atomically (temp + rename). `sync()` fetches `GET /v1/models`, writes the
  snapshot, and returns `ok` without network/without touching the snapshot when the key is
  unset. Live rows without a valid name (non-empty, ≤ 128 chars) are skipped and the live
  list is capped so the merged descriptor stays ≤ 8192 models; a malformed snapshot falls
  back to the static baseline. Capabilities: `["vision"]` on `jev-1.16.0`, `jev-1.14.0`
  and aliases (`jev-latest`, `jev-preview`), `[]` on `jev-1.13.0`; for any other name,
  versioned `jev-<major>.<minor>.*` gets vision from minor 14, aliases/unversioned names
  get vision.
- **Pricing.** Every model's rules are `input_tokens` 0.042/1M, `output_tokens` 0.0/1M,
  `requests` 0.0/1 (`sort_price` 0 for the decision canonical usage `{requests: 1}`); the
  list price is used (the 50% intro through 2026-12-31 is noted in `docs/keys-needed.md`;
  an operator can override with `admin_models_set_price`).
- **Tests and live smoke.** Unit tests: choice parity fixture with aimlapi, noul/score/box
  request and answer mapping, assets + header, error mapping, snapshot merge/fallback,
  pricing/capabilities, descriptor limits, keyless sync no-op, settings validation.
  Conformance on the built wasm: `describe`, `contract`, `descriptor`, `sync`, `install`
  pass (the kit currently has no decision-surface or chat check for a decision-only
  plugin; `error_return` is skipped for lack of chat/opaque entries). Live smoke
  (dev-vault `JEV_API_KEY`, 2026-12-24): install + set key + refresh → 5 model names
  (`jev-1.16.0`, `jev-1.14.0`, `jev-1.13.0`, `jev-latest`, `jev-preview`) written to
  `/data/catalog.json`; `POST /v1/decisions` with `jev-latest` noul (`billing`: 0.99;
  315 input / 20 output tokens, $0.00001323); `POST /v1/decisions` with `jev-1.16.0`
  default choice (`tone`: `calm`, confidence 1.0; 349 input / 42 output tokens,
  $0.000014658); total $0.000027888 (< $0.001).

**Refs.** D147, D150, D155; `crates/provider-jev/*`; `spec/provider-contract.md`;
`spec/data-shapes.md` §§3, 5; `spec/L3-flows/standardized-surfaces.md`;
`docs/keys-needed.md`.

**Tests.** `cargo test -p atomic-router-provider-jev --lib` (19 tests);
`cargo build --release --target wasm32-wasip2 -p atomic-router-provider-jev`;
conformance on `target/wasm32-wasip2/release/atomic_router_provider_jev.wasm`.

---

## D168 — Decision envelope `assets` in `translation::decisions` (Stream 5, D150)

*2026-12-24*

**Decision.** `translation::decisions::DECISION_TOP_LEVEL` includes `assets` alongside
`model`, `state` and `questions`, so `assets` is no longer treated as an unknown client
extension. `decode_decision_request` copies a non-null, non-empty `assets` object into
the normalized `atomic-router.decision.request/v1` envelope verbatim (omitted when absent,
null or `{}`), matching the "optional and omitted when empty" rule of
`spec/provider-contract.md`; typed questions (`noul`/`score`/`box` and their `criteria`)
already pass through `questions` verbatim. Responses stay pass-through (encoded with
`schema` stripped and the request's top-level extensions re-emitted). aimlapi's decision
module keeps accepting default choice questions and rejects new types with 400
`invalid_request` unchanged (it is not edited by this stream).

**Refs.** D88, D92, D103, D150; `crates/translation/src/decisions.rs`;
`spec/provider-contract.md`; `spec/data-shapes.md` §5;
`spec/L3-flows/standardized-surfaces.md`.

**Tests.** `cargo test -p atomic-router-translation --lib` (assets normalized and not an
extension; empty/absent assets omitted; typed questions preserved verbatim).

---

## D156 — `provider-openrouter` dynamic catalog: 489 chat + 43 embedding models, public listing, capability/price mapping (Stream 2a)

*2026-12-24*

**Decision.** Implements the D147 best practice for `crates/provider-openrouter` while
keeping the D125 chat/embedding behavior and settings unchanged.

- **Sync and listing.** `sync()` reads the `base_url` (default
  `https://openrouter.ai/api/v1`), the optional attribution settings, and calls
  `GET {base_url}/models` then `GET {base_url}/embeddings/models`. The listing requests
  are sent **without `Authorization`**: `GET /api/v1/models` is public and the
  authenticated response is account-filtered (measured 2026-12-24: 489 public chat models
  vs 457 with the dev key); `HTTP-Referer`/`X-Title` are forwarded when set. A missing
  required `api_key` is still a no-op `ok` without network (D147); the key is used by
  `invoke()`, not by catalog listing. Every 2xx `data` array is required; a non-2xx or
  missing `data` is a sync failure (previous snapshot kept). Hosts stay `["openrouter.ai"]`
  and there are no new settings.
- **Mapping.** Chat items (`surface = chat`) map per-token USD strings (`prompt`,
  `input_cache_read`, `completion`) to per-1M-token rules rounded to 1e-9 per 1M
  (`input_tokens`, `cached_input_tokens`, `output_tokens`); a missing, negative (`-1`,
  variable router models) or non-finite value omits that rule, so a model with no fixed
  price is `{"currency":"USD","rules":[]}` (D147, 9 models today). Free models keep
  zero-rate rules. Capabilities are derived into the closed set: `streaming` always;
  `tools` when `supported_parameters` contains `tools`; `vision` when
  `architecture.input_modalities` (or the modality input half) contains `image`;
  `reasoning` when `supported_parameters` contains `reasoning`/`include_reasoning`/
  `reasoning_effort` or the `reasoning` object is non-null; `audio_in`/`audio_out` from
  the input/output modalities. Embedding items (`surface = embedding`) map `prompt` to
  `input_tokens` only and carry no capabilities (matching D125's baseline). Items with an
  empty or > 128-char `id` are skipped; `(surface, declared_name)` is deduped, sorted by
  surface then name, and capped at `MAX_MODELS = 8192` (measured 489 + 43 = 532).
- **Snapshot and describe.** Snapshot `/data/catalog.json`,
  `{"schema_version":1,"models":[{declared_name,surface,capabilities,price{rules}}]}`,
  written atomically (`.tmp` + rename), `catalog_ttl_s = 86400`. `describe()` returns the
  snapshot's models when a valid non-empty snapshot exists (the live list is
  authoritative, so removed models vanish) and falls back to D125's 16 static baseline
  models on a missing, malformed, wrong-version or empty snapshot; the static descriptor
  keeps settings, hosts and entries unchanged.
- **Tests and smoke.** Unit tests cover snapshot round-trip, capability/price mapping
  (vision/tools/reasoning/audio, free, `-1` empty rules, embedding), malformed/absent
  snapshot fallback, 8192 caps, public listing headers and keyless no-op. Live read-only
  smoke through `admin_plugins_install` (keyless: 16 baseline models) +
  `admin_settings_set` + `admin_plugins_refresh`: 0.84 s → 532 models (489 chat, 43
  embedding), `/v1/models` 532 entries, snapshot 157,643 bytes, `openrouter/auto` pricing
  `rules: []` with `null` token rates. Cost $0 (listing only). Conformance kit passes on
  the wasm.

**Refs.** D125, D147, D154, D155; `crates/provider-openrouter/src/lib.rs`.

---

## D157 — `provider-fal` dynamic catalog: 1,493 dynamic media entries + 8 curated + `fal_schema`, pricing prose, catalog base-URL settings (Stream 2a)

*2026-12-24*

**Decision.** Implements the D147 best practice for `crates/provider-fal`, keeping the
eight curated media entries and their static estimates and the Queue opaque behavior.

- **Sync and listing.** `sync()` walks all `GET {api_base_url}/v1/models?limit=100` cursor
  pages (`has_more`/`next_cursor`, cursor percent-encoded, repeated cursor/page-limit
  guards) — measured 2026-12-24: 15 pages, 1,500 unique endpoints, ~11.7 s. The endpoint
  accepts unauthenticated listing but rate-limits after the first page (HTTP 429
  measured), so with the required `api_key` present the listing sends
  `Authorization: Key <key>`; a missing `api_key` is a no-op `ok` without network (D147).
  The seven curated endpoint ids (unique across the eight curated entries: flux/schnell,
  ideogram/v4.6/edit, pixverse/v6/text-to-video, heygen-voice/turbo, cohere-transcribe,
  esrgan, imageutils/rembg) are skipped from the dynamic set. The static `fal_schema`
  tool entry is added alongside the eight curated entries; dynamic entries are capped to
  `8192 - 9 = 8183` so the total descriptor entries stay ≤ 8192.
- **Pricing prose merge (best effort).** After the listing, `sync()` fetches
  `{fal_base_url}/api/models?page=N` (37 pages of 40, ~26 s; 1,449 items, 918 with
  `pricingInfoOverride`/`billingMessage`) and appends the prose as `Pricing: …` to the
  matching dynamic entry's description (newlines flattened, description bounded to 2,400
  chars). Pricing failures log WARN and keep the listing; the endpoint's price stays
  `{"currency":"USD","rules":[]}` (D147 unknown price). Total measured refresh ~38 s
  (inside `sync_ms = 180000`).
- **Entries.** Dynamic entry name `fal_<slug>` where `slug` is the endpoint id lowercased
  with runs outside `[a-z0-9-]` replaced by `_` (no collisions across 1,500 endpoints;
  longest name 66 chars). Kind `media`, generic permissive `input_schema`
  `{"type":"object","properties":{},"additionalProperties":true,"description":…}`,
  `output_schema: null`, empty price rules. Description: `display_name — description`
  (falling back to the endpoint id) plus `(fal endpoint <id>; model_url: <url>)` and the
  optional pricing prose. Tags: `fal`, `media`, category and metadata tags, deduped,
  capped at 16. Invoking a dynamic media entry resolves its name back to the
  `endpoint_id` from the snapshot and submits through the generic Queue path with no
  required-field checks and no `measures.usd` (unknown price reports cost 0).
- **`fal_schema` static tool.** Kind `tool`, name `fal_schema`, price `calls = 0.0`
  (free), required `endpoint_id` in its input schema, invoked on `surface = tool` through
  the opaque envelope (no `api_key` needed): `GET
  {fal_base_url}/api/openapi/queue/openapi.json?endpoint_id=<percent-encoded>` and returns
  the raw JSON text in an opaque response with `measures.calls = 1` and no `usd`.
  Upstream non-2xx maps through `upstream_http_error`.
- **Snapshot and describe.** `/data/catalog.json`,
  `{"schema_version":1,"entries":[{name,endpoint_id,description,tags}]}`, atomic
  `.tmp` + rename, `catalog_ttl_s = 86400`; missing/malformed snapshot yields the 9
  static entries (8 curated + `fal_schema`). Valid snapshots append deduped dynamic media
  entries after the static ones; removed endpoints vanish. Measured snapshot 853,170 bytes
  for 1,493 entries.
- **Settings and hosts.** Settings add optional `api_base_url` (url, default
  `https://api.fal.ai`, model listing base) and `fal_base_url` (url, default
  `https://fal.ai`, pricing prose + OpenAPI base) after the existing four; both are
  validated as http(s) URLs when present and exist so the conformance kit (which rewrites
  every `url` setting to its loopback stub) and tests can point them at a stub. Hosts add
  `api.fal.ai` and `fal.ai` alongside `queue.fal.run`.
- **Conformance stub touch (cross-stream).** Because the kit's opaque check invokes the
  first tool entry (`fal_schema`), `crates/conformance/src/matrix.rs` (Stream 3's file)
  gains three canned path-stub routes — `api/openapi/queue/openapi.json`, `api/models`,
  `v1/models` — so the kit never calls the real fal.ai/api.fal.ai. This is the only edit
  outside the two provider crates and docs.
- **Tests and smoke.** Unit tests cover snapshot round-trip, endpoint mapping (generic
  schema, empty rules, description/model_url/pricing prose, bounded description),
  curated-endpoint skip + dedupe, malformed/absent snapshot fallback, 8192 caps, optional
  URL validation, keyless no-op and hosts. Live read-only smoke through
  `admin_plugins_install` (keyless: 9 entries incl. `fal_schema`) +
  `admin_settings_set` + `admin_plugins_refresh`: 38.58 s (second 37.83 s) → 1,502 entries
  (1,493 dynamic + 8 curated + `fal_schema`), 912 dynamic entries with pricing prose,
  curated `fal-ai/flux/schnell` skipped (`fal_fal-ai_flux_schnell` absent), snapshot
  853,170 bytes; MCP `tools/call` of `fal_schema` for `fal-ai/flux/schnell` returned the
  8,366-char OpenAPI JSON. Cost $0 (listing + OpenAPI only). Conformance kit passes.

**Refs.** D126, D147, D154, D155; `crates/provider-fal/src/{lib,opaque}.rs`;
`crates/conformance/src/matrix.rs`.

---

## D158 — `provider-aimlapi` dynamic catalog: models/tools mapping, pricing derivation and snapshot (Stream 2b of D147)

*2026-12-24*

**Decision.** Implements D147 for `provider-aimlapi`: `catalog_ttl_s = 86_400`; `sync()`
fetches `GET {base_url}/models?include=pricing` and `GET {tools_base_url}/v1/tools` and
writes `/data/catalog.json` atomically (temp file in `/data` + rename, `schema_version: 1`);
`describe()` returns the existing static baseline plus the last snapshot (missing or
malformed snapshot → static baseline, never an error). A missing/blank `api_key` makes
`sync()` a no-op `ok` without network, leaving the snapshot unchanged; both upstream
requests must succeed before the snapshot is replaced.

- **Models.** Live measurement 2026-12-24: 1,511 rows / 793 unique ids. Row `type` maps to
  the standardized model surfaces: `openai/chat-completions`, `anthropic/messages`,
  `openai/responses/submit`, `anthropic/batches*` → `chat`; `openai/embeddings` →
  `embedding`; `internal/decisions` → `decision`; `internal/text-to-speech` → `audio_tts`;
  `internal/speech-to-text/submit` → `audio_stt`; `realtime/*` → `realtime`. Media-only
  rows (image/video/audio-generation/OCR; 346 ids) have no standardized model surface and
  stay covered by the six static media entries (each accepts a `model` argument), so the
  catalog exposes **448 models over 447 ids** (one id has both `chat` and `decision` rows;
  the 12 static baseline models are all present live and win the `(surface, declared_name)`
  dedupe). The row-type table is `row_surface`; representative row order per id prefers
  `openai/chat-completions`, `anthropic/messages`, `openai/responses/submit`.
- **Prices.**
  - `chat`: `input_tokens` (token, `provided`/`user`/`inference`), `cached_input_tokens`
    (`cached`), `output_tokens` (`generated`/`inference`, else any `generated`), each at
    the upstream `price`/`per` verbatim (per 1M).
  - `embedding`: `input_tokens` from the provided token rate.
  - `decision`: `requests` = input token rate × 50 tokens, matching the static baseline's
    `liquid/d1.2` ($0.02/M → $0.000001/request); `scaledown/classify` $0 stays 0.
  - `audio_tts`: `seconds` from a `second` unit, else the input token rate × 6 text tokens
    per audio second (static `openai/tts-1` $0.015/1k → $0.00009/s).
  - `audio_stt`: `seconds` from a `second` unit, else the input token rate × 6 (the three
    token-priced STT rows).
  - `realtime`: `seconds` from a `second` unit (per 60), else (highest provided + highest
    generated token rate) × 30 tokens/s as a blended estimate.
  - No matching rate → `{"currency":"USD","rules":[]}` (D147 unknown price).
- **Capabilities (chat only).** `streaming` always; `tools` when the description mentions
  tool calls/function calling/tools; `vision` when it mentions vision/image input/image
  understanding; `reasoning` when it mentions reasoning/thinking.
- **Agent Tools.** 979 tools → `aimlapi_tools_<slug>` `tool` entries (slug = tool `id`
  lowercased with non-alphanumerics → `_`); description keeps the tool text (capped) plus
  the Agent Tools id and price text (`$0.013 per call`, `from $… (tiered)`, or pricing
  passthrough); tags `aimlapi`/`tools`/`agent-tools` plus provider and capabilities;
  price `calls` 0 + `usd` 1 (same as `tools_run`). Schema is the `tools_run` schema minus
  `tool` (`required: ["input"]`); `invoke` resolves the `tool_id` from the snapshot and
  forces it into the POST `/v1/tools/run` body, so the entry pins the tool.
  Entries = 8 static + 979 dynamic = **987**.
- **Hosts/settings unchanged** (`api.aimlapi.com`, `tools.aimlapi.com`; `api_key`,
  `base_url`, `tools_base_url`). All existing surfaces/mappings/behavior stay.
- **Measurements (live smoke via `admin_plugins_install` + `admin_settings_set` +
  `admin_plugins_refresh`, 2026-12-24, $0 listing calls).** Keyless descriptor = static
  baseline (12 models / 8 entries). Keyed refresh: 2.84–3.53 s (sync ~2.4 s; sync budget
  180 s); 448 models / 987 entries after; descriptor 0.93 MiB (cap 16 MiB); snapshot
  453,468 bytes; keyless refresh with snapshot 0.43 s (two describes + two ingests, so
  describe ≈0.15 s, well under `describe_ms` 5 s). Removing one snapshot entry and
  refreshing (keyless) drops it from `admin_tools_list` (987 → 986); a keyed refresh
  restores it.

**Why.** The static 12-model table and 8 opaque entries covered a sliver of aimlapi's live
catalog; the snapshot is the D147 rule and needs no host change.

**Cost.** Snapshot ~0.45 MB per plugin data dir; descriptor ~0.93 MiB on every
describe/refresh; decisions use an approximate per-request conversion and realtime a
blended tokens/s estimate; media-only model ids are advertised through the static media
entries' `model` arguments rather than as model rows.

**Refs.** D117, D121, D122, D147, D155; `crates/provider-aimlapi/src/{lib,catalog,opaque}.rs`;
`README.md`; `docs/architecture.md`; `skills/atomic-router-plugins/SKILL.md`;
`spec/implementation-plan.md`.

**Tests.** `crates/provider-aimlapi/src/catalog.rs`: row→surface/price mapping (chat caps,
embedding, decision, tts, stt, realtime, media-only skip), tool→`aimlapi_tools_*` entry
mapping and schema, snapshot round-trip + atomic writer + absent/malformed fallback,
keyless no-op sync; `opaque.rs` dynamic entry acceptance and `tools_run_body` tool
override; existing descriptor contract-limit test (448 models / 987 entries ≤ 8192 via
live smoke); conformance kit on the wasm (generous budgets, keyless static baseline).

---

## D159 — `provider-monid` dynamic endpoint catalog, `provider-hirebase` static no-op (Stream 2b of D147)

*2026-12-24*

**Decision.** Implements D147 for `provider-monid` and finishes `provider-hirebase`.

- **Monid mapping.** `catalog_ttl_s = 86_400`; `sync()` pages
  `GET {base_url}/public/v1/endpoints?limit=50` with the returned `cursor` (50 is the API
  maximum; 5,202 endpoints = 105 pages, checked against a 500-page bound), maps every
  endpoint to a `tool` entry `monid_{provider}_{endpoint}` (provider and endpoint parts
  lowercased, non-alphanumerics → `_`; names over 128 chars become the first 119 chars +
  `_` + `sha256(name)[..8]`, 2 live names hit this), writes `/data/catalog.json` atomically
  (`schema_version: 1`), and keeps the 8 static entries (static names win any dedupe;
  entries = 8 + 5,202 = **5,210**). Each dynamic entry uses the generic `monid_run`
  composite input schema without `provider`/`endpoint` (the same `input`
  `{body, queryParams, pathParams}` plus `max_cost_usd`/`tag`/`wait_ms`), price
  `calls` 0 + `usd` 1 (actual cost in `measures.usd`), description = display name +
  display description + `(Monid <provider> <endpoint>; <price text>.)` (price text for
  PER_CALL/PER_RESULT/PER_UNIT/TIERED/PER_UNIT_MATRIX; capped at 1200 chars), tags `monid`/
  `tools`/provider + categories + endpoint tags. `invoke` resolves `(provider, endpoint)`
  from the snapshot entry and pins them into the `monid_run` request (`input` and cost
  arguments come from the caller). Missing/blank `api_key` → no-op `ok` sync; a failed page
  keeps the previous snapshot; missing/malformed snapshot → static 8 entries.
- **Measurements (live smoke 2026-12-24, $0 public listing).** Keyless descriptor = 8
  entries. Keyed refresh: **62.93 s** first run (cold, ~0.6 s/page) and **22.14 s** second
  run (~0.2 s/page), both well under `sync_ms` 180 s, so no config raise and no persisted
  cross-sync cursor are needed. Descriptor = **5,210 entries**, compact JSON **7.68 MiB**
  (cap 16 MiB), snapshot 1,909,796 bytes; keyless refresh with the snapshot took 0.73 s
  for two describes + two ingests (describe ≈0.3 s, well under `describe_ms` 5 s; host
  `admin_tools_list`/`tools/list` handle 5,210 entries, `tools/list` 53 pages). No change
  to `sync_ms`, `describe_ms` or `MAX_DESCRIPTOR_BYTES`.
- **Hirebase.** Contract 0.2.0 no-op `sync()`, 15 static tools, `catalog_ttl_s = 0` (the
  provider has no listing endpoint); descriptor unchanged; added a unit test asserting
  `sync()` returns `ok` and the descriptor stays static (15 tools, TTL 0). `SKILL.md`
  untouched (Stream 6 owns the rename).
- **Docs truth.** `README.md`, `docs/architecture.md`, `skills/atomic-router-plugins/
  SKILL.md` and `spec/implementation-plan.md` now state aimlapi's 1,511 rows / 793 ids →
  448 models + 979 Agent Tools, monid's 5,202-endpoint dynamic catalog, the static
  12-model aimlapi baseline, and the two new `catalog.rs` files.

**Why.** Monid's hand-picked 8 of 5,202 endpoints and aimlapi's curated slice were the
reason for D147; monid's structured catalog lists description and price text that fit a
generic per-endpoint tool with the existing `monid_run` semantics. Hirebase has no listing
API, so it stays static by declaration (`catalog_ttl_s = 0`).

**Cost.** Monid snapshots (~1.9 MB) and descriptors (~7.7 MiB) are the largest per-plugin
payloads; every describe re-parses the snapshot in the guest (~0.3 s) and the host stores
5,210 catalog rows; dynamic entries rely on `monid_inspect` for per-endpoint input
schemas; sync spends 22–63 s of background time per TTL expiry.

**Refs.** D127, D130, D147, D151, D155; `crates/provider-monid/src/{lib,catalog,opaque}.rs`;
`crates/provider-monid/Cargo.toml` (`sha2`);
`crates/provider-hirebase/src/lib.rs`; `README.md`; `docs/architecture.md`;
`skills/atomic-router-plugins/SKILL.md`; `spec/implementation-plan.md`.

**Tests.** `crates/provider-monid/src/catalog.rs`: entry-name normalization and >128-char
hash suffix, endpoint mapping (description/price text/tags), `monid_run` composite schema
parity, cursor page parsing, snapshot round-trip + atomic writer + malformed fallback,
keyless no-op sync; `crates/provider-hirebase/src/lib.rs`: static 15-tool descriptor,
TTL 0 and no-op `sync()`; conformance kit on both wasms (generous budgets); live smoke
counts 5,210 monid entries and 15 hirebase entries.

---

## D160 — `call-plugin` host details and nested attempt attribution (Stream 3 of D148)

*2026-12-24*

**Decision.** Implements the D148 host `call-plugin` import in `provider-host`.

- **Call context.** `HostInvocation` carries a `CallContext {request_id,
  attempt_counter, depth, outer_deadline, telemetry_sink}` (`Arc<AtomicU64>` counter,
  shared per request). Every `invoke` caps the context's `outer_deadline` to its own
  `attempt_deadline` (min of the two) so nested calls cannot outlive the outer attempt.
  `ProviderHost` keeps `DependencyProvider` (declared ids, installed row, entry/model
  price lookup, wasm bytes, data dir) and surface deadlines (`HostConfig` gains
  `tool_run_ms`, `media_ms`, `decision_ms`, `audio_ms`, `embedding_ms`, `total_ms`).
  `StoreDependencyProvider` (`control::plugins`) backs it over the store; the conformance
  kit has its own map-backed implementation.
- **Semantics.** Declared match by id string or key form → else `400
  dependency_not_declared`; `realtime` → `400 unsupported_surface`; nesting > 8 → `502
  dependency_depth`; missing or `incompatible` dependency → `502 dependency_unavailable`
  (`error` is callable); opaque entry lookup by `manifest.name` + matching kind → `404
  unknown_entry`; standardized model lookup → `404 unknown_model`. The nested call uses
  the dependency's wasm, settings snapshot, hosts and `/data`, with deadline
  `min(now + surface deadline, remaining outer deadline)`. The dependency's
  `provider-error` is returned verbatim; host timeouts become `{504, timeout}`; trap is
  `{502, wasm_trap}`; protocol errors `{502, dependency_error}`. Nested streams are
  drained and returned as a host `StreamReader<Vec<u8>>` (the attempt is recorded with
  the response usage scanned from its `usage` event).
- **Attribution.** `AttemptDraft` gains an explicit `attempt_index`; every request
  recorder allocates outer attempt indices from the shared context counter before the
  call, so nested calls take subsequent indices in occurrence order and `build_record`
  sorts attempts by index. Nested attempts are emitted through an `AttemptSink` into a
  per-request `telemetry::AttemptBuffer` while the outer call is running and drained into
  the request draft before `Telemetry::record` (the `requests` row is written in the
  same transaction; `Db::insert_attempts` is the standalone nested-insert helper). Cost
  uses the dependency's effective price and normalized usage, so `requests.*` sums, the
  budget, `by_plugin` and CSV include nested cost unchanged. A failed nested call still
  emits its attempt row (status/error code/http status) and does not fail the outer call
  by itself.
- **Setup.** `telemetry` now depends on `provider-host` (the `AttemptSink` trait) — the
  allowlist test and `spec/implementation-plan.md` table are updated.

**Refs.** D148, D154; `crates/provider-host/src/{lib,invoke,host_api,pool,realtime}.rs`;
`crates/telemetry/**`; `crates/store/src/records.rs`; `crates/control/src/plugins.rs`;
`crates/ingress/src/{attempts,surfaces,tool_loop,images,realtime}.rs`;
`crates/mcp/src/{tools,server}.rs`.

**Tests.** `p12_dependencies.rs` call-plugin paths and attribution; provider-host,
telemetry, ingress and mcp unit tests.

---

## D161 — Dependency install resolution, cycle validation and boot repair (Stream 3)

*2026-12-24*

**Decision.** `control::install_source` and boot `Control::install_bytes` share the D148
resolver before any catalog/module write for the dependent.

- **Closure first.** After the pre-hook `describe()` exposes `dependencies`, the resolver
  builds the missing closure recursively: already-installed keys satisfy the dependency
  (one version per key); a missing pinned id resolves to itself; a missing key form
  resolves to the dependent's own tag when the dependent is a GitHub install in the same
  `<org>/<repo>`, else `github_latest_tag` (`/releases/latest` redirect); a missing
  `local:<stem>` is `400 invalid_request` `details.field = "dependencies"`. Each missing
  dependency is fetched and described in a scratch `/data` dir; the graph is checked for a
  cycle (installed plugins + pending nodes) before anything is written → `400
  invalid_descriptor` (`details.errors` names the cycle).
- **Install order and failures.** Missing nodes install in topological order, each as its
  own atomic install (record, catalog, module, hook, dynamic sync). On any failure the
  already-installed dependencies stay installed and the dependent fails with `install_failed`
  `details.stage = "dependency"` and `details.dependency = <declared id>` (502).
- **Cycle validation on refresh.** `catalog::validate_descriptor` now also checks
  `shared::validate::dependency_cycle` across installed plugins with the candidate's edges
  replaced, so `apply_descriptor` (install, refresh, sync) rejects a cycle with
  `invalid_descriptor {errors}`. `shared::validate::dependency_cycle` is the pure DFS used
  by both the catalog and the install closure.
- **Boot.** `Control::repair_dependencies` replaces the D154 stub: after boot defaults,
  every active plugin's missing dependencies are resolved/installed with the same rules;
  failures (including missing local deps) warn and leave the plugin active with the
  dependency in `missing_dependencies`. Boot defaults resolve dependencies transitively
  through `install_bytes`.
- **Settings.** Dependencies install with no settings; the operator sets their keys as
  usual; a dependency's `get-setting` reads its own snapshot (`settings.snapshot(key)`).

**Refs.** D148; `crates/control/src/{plugins,lib}.rs`; `crates/catalog/src/{ingest,lib,refresh}.rs`;
`crates/shared/src/validate.rs`; `crates/atomic-router/src/lib.rs`.

**Tests.** `p12_dependencies.rs` pinned/key/latest/installed/missing/failure/cycle/boot
repair; `catalog::ingest` cycle unit test; `shared::validate` cycle unit test.

---

## D162 — Remove guard, admin args, conformance dependency map and fixtures (Stream 3)

*2026-12-24*

**Decision.** Finishes the admin and conformance half of D148.

- **Remove guard.** `admin_plugins_remove` takes `force` (`DELETE /plugins/{id}?force=true`,
  MCP flat `force`); without `force`, a plugin that is a declared dependency (by key) of
  any installed plugin returns `409 conflict` with `details.dependents = [installed ids]`.
  Forced removal leaves dependents active with the dependency in `missing_dependencies`;
  calls answer `502 dependency_unavailable`. `Plugin` already carries `dependencies`,
  `missing_dependencies`, `catalog_ttl_s`, `synced_at`, `sync_error` (D154).
- **Conformance.** `run_with_dependencies` + `--dep <declared-id>=<wasm>` build a
  map-backed dependency resolver by describing each mapped wasm; settings snapshots and
  loopback hosts are built per dependency. Checks: `dependencies` (ids, duplicates, self,
  cycles, map coverage) and `call_plugin` (uses the `call_dep`/`call_undeclared` fixture
  tools when present: round-trip envelope, dependency provider-error propagation,
  undeclared rejection). Both print `skipped: no dependencies` for plain plugins; combo
  plugins without the fixture tools report the resolved dependency count.
- **Fixtures.** `test-dep-plugin` exposes `dep_echo` (price `$0.25/call`; `message =
  "fail"` returns `provider_error{400, dep_error}`, `message = "timeout"` spins) and the
  `dep_slow` media entry (spins). `test-plugin` gains `dep-caller` (`call_dep`,
  `call_undeclared`, and a forwarding `dep_echo` for chain depth tests; optional
  `fail`/`slow`/`missing_entry`/`missing_model` fixture arguments), `dep-failure`
  (two GitHub key-form dependencies, one failing asset) and `install-fail` (install hook
  error) features, keeping `dynamic`/`incompatible` intact.

**Refs.** D148; `crates/control/src/plugins.rs`; `crates/conformance/src/{lib,main,matrix}.rs`;
`crates/test-plugin/**`; `crates/test-dep-plugin/**`; `spec/data-shapes.md`
(details shapes for `dependency`/`dependents`).

**Tests.** `crates/atomic-router/tests/p12_dependencies.rs` (8 tests);
`cargo test -p atomic-router-conformance`; conformance CLI on the dep-caller fixture with
`--dep` and on the plain test-plugin (skipped).

---

## D174 — Admin UI dependency and sync views (Stream 7 of D147/D148)

*2026-12-24*

**Decision.** The admin SPA (`ui/src`, committed `ui/dist`) reads the D147/D148 plugin
fields without new admin ops.

- **Client types and API.** `Plugin` gains `dependencies`, `missing_dependencies`,
  `catalog_ttl_s`, `synced_at`, `sync_error`. `adminApi.plugins.remove(id, force?)` sends
  `DELETE /plugins/{id}?force=true` only when `force` is true; `errorDependents(error)`
  extracts `details.dependents` from a 409 remove-guard envelope.
- **Plugins list.** Dependency ids render as installed (green) / missing (amber) badges
  under the plugin name (`DependencyBadges`). A Catalog column shows a `static` badge or a
  `dynamic` badge with human TTL (`formatTtl`), last sync relative time (full timestamp in
  the tooltip) or `never synced`, and a truncated `sync_error` with an alert icon. The
  refresh button tooltip states static vs dynamic (dynamic runs `sync()` and may take a
  while); the refresh toast reports a returned `sync_error`.
- **Plugin detail.** The record card adds Dependencies (badges), Catalog (dynamic + TTL in
  seconds), Last sync and Sync error rows; a warning banner shows `sync_error`; the refresh
  tooltip matches the list and a dynamic sync failure toasts `Sync failed: …`.
- **Remove dialog (`RemovePluginDialog`, shared by list and detail).** Dependents are
  computed client-side from the installed plugin list using the same key-form rule as
  `shared::validate::dependency_plugin_key` (a pinned GitHub id → its key form, `local:` →
  itself) and listed with a `force = true` checkbox that unlocks the destructive action
  (the button stays disabled while dependents are listed and force is unchecked). A 409
  `details.dependents` response updates the list, shows the error envelope and keeps the
  dialog open.
- **Tests.** `p7_admin_ui.rs` adds a committed-bundle content check (dependency badges,
  dynamic-catalog metadata, force remove present in `ui/dist`) and an admin JSON check of
  the five fields on install/list/get.

**Refs.** D131, D147, D148; `ui/src/lib/{types,api,format,status}.ts`;
`ui/src/components/{DependencyBadges,RemovePluginDialog}.tsx`;
`ui/src/pages/{Plugins,PluginDetail}.tsx`; `crates/atomic-router/tests/p7_admin_ui.rs`.

**Tests.** `cd ui && npm ci && npm run build && npm run typecheck`;
`cargo test -p atomic-router --test p7_admin_ui` (5 tests).

---

## D171 — `provider-jobs` implementation: six workflow tools, `/data` state, confirmation, duplicate guard and dependency attribution (Stream 6 of D151)

*2026-12-24*

**Decision.** `crates/provider-jobs` implements the D151 combo plugin as a contract-0.2.0
guest with no settings, no hosts, `catalog_ttl_s = 0`, static catalog, and the three D151
dependencies (`hirebase`, `atomic-mail`, `jev` key-form GitHub ids). The bundled `jobs`
skill lives at `skills/jobs/SKILL.md` (matching `skills/atomic-mail/SKILL.md`);
`spec/implementation-plan.md`'s manifest line is corrected to that path. All six tools are
`kind = tool` with price `{"calls": 0.0}`, use `atomic-router.opaque.request/v1` /
`.response/v1` with `usage.measures.calls = 1`, and every external action is a declared
`call-plugin` call:
- `jobs_profile`: `/data/profile.json` skeleton + fixed 15-field missing list (10 top
  fields, `preferences` as 5 subfields) with templated `next_question`; `set` validates
  known fields/types (400 `invalid_request`) and shallow-merges top-level fields (one
  extra level for `preferences`); `ingest` requires `consent_upload:true` (else opaque
  `is_error:true` privacy prompt), validates PDF/DOCX/text mime and the 5 MB decoded
  limit, calls `hirebase_embed_resume`, maps the parsed resume to profile-shaped
  suggestions in `/data/profile_suggestions.json`, returns `{parsed, applied:false}`;
  `set` with `apply:true` merges those suggestions (plus an optional corrective `patch`)
  and clears them; `reset` removes profile/suggestions.
- `jobs_create_resume`: deterministic `brief` (profile, target, 5 required sections,
  anti-slop rules/banned phrases); `validate` emits `missing_heading` (name/contact,
  summary, experience, skills, education), `banned_phrase`, `first_person`,
  `long_bullet` (>220 chars), `missing_marker`, `missing_dates`, `no_metric`; `save`
  refuses while warnings remain (`is_error:true`, nothing written), otherwise writes
  `/data/resume.md` and `/data/resumes/<job_id>.md` atomically (safe `[A-Za-z0-9._-]`
  `job_id`); `embed:true` needs `consent_upload:true`, calls `hirebase_embed_resume`,
  writes `/data/resume_embedding.json`; `get` returns the saved text.
- `jobs_find_companies`: maps `filters` to Hirebase arguments (`locations` →
  `geo_locations`, `work_arrangement` → `location_types`, `seniority` → `experience`
  canonical Entry/Junior/Mid/Senior/Executive, `industry`, `job_category`, `salary_min` →
  `salary.min`, `days_ago`); `estimate:true` calls free `hirebase_estimate`; otherwise
  `hirebase_neural_search` with `query`, the saved resume embedding (`vectors`) or
  resume/profile summary (`query`), or `hirebase_search_jobs` for filters only; groups
  `open_roles` by company sorted by `job_count` desc then name; optional
  `include_company_profiles` calls `hirebase_search_companies` (limit 1) per company.
- `jobs_get_contacts`: resolves `company`/`company_slug` to one open job with
  `hirebase_search_jobs` (limit 1, $0.005) when `job_id` is absent; maps `roles` to
  `relationships` or `functions`; submits `hirebase_contacts` and polls
  `hirebase_task_status` with 1 s → 3 s backoff inside `wait_ms` (0–55 s, default 30 s);
  returns `{pending:true, task_id}` when not terminal and resumes with `task_id`;
  `enrich:true` submits one `hirebase_contacts` `linkedin_url` reveal per top contact
  that has a `linkedin_url` and persists pending reveal groups in
  `/data/contacts_tasks.json` so a later `task_id` call merges the reveals. Failed tasks
  return `is_error:true` with `{error_code, error, retryable}`; costs stay 0 at submit
  (settled by Hirebase when the task finishes) and the `costs.note` states the pricing.
- `jobs_match`: loads `/data/resume.md` or `resume`; takes `jobs` objects and/or fetches
  `job_ids` with `hirebase_get_job`; dedupes, caps at 8 jobs; builds one
  `atomic-router.decision.request/v1` with state `{resume, jobs:[{id,title,company,
  description,requirements}]}` (requirements from `requirements`, `requirements_summary`
  or up to 4 `skills`), one `score` question `fit_<job_id>` with criteria `no fit`…
  `excellent` and up to 4 `noul` `must_<job_id>_<n>` questions with true/false criteria;
  ranks by score desc then confidence desc then input order.
- `jobs_send_resume`: builds the exact preview (recipient validation, ≤ 50 recipients,
  1 MB attachment, resume attachment from `/data/resume.md` or explicit base64, SHA-256
  `resume_hash`); without `confirm:true` returns `is_error:true` with the preview and
  "show this to the user and call again with confirm:true" and sends nothing; with
  `confirm:true` checks `/data/applications.jsonl` for the same
  `(job_id|company, to, resume_hash)` within 24 h (`resend:true` bypasses), calls
  `mail_send_email`, appends `{job_id?, company?, to, subject, resume_hash, filename,
  sent_at, result}` atomically, and returns `{sent, to, subject, message_id?, result}`.

Costs are reported as `{total_usd, items:[{plugin, entry, usd}]}` (Jev estimated from
input tokens at $0.042/Mtok, rounded to 9 decimals; Hirebase from `measures.usd`; Atomic
Mail 0) and the router records the real nested attempts on the same request.

**Why.** The design's deterministic-tools / agent-writes-prose split needs the plugin to
own state, validation, composition and attribution; a generic `Deps` trait over
`call-plugin`/clock/sleep keeps every handler unit-testable without a wasm host (25 tests
with a stub dependency).

**Refs.** D148, D149, D150, D151; `crates/provider-jobs/*`; `skills/jobs/SKILL.md`.

**Tests.** `cargo test -p atomic-router-provider-jobs --lib` (25 tests: profile
merge/validate/missing/next_question/ingest/apply, resume anti-slop checks, find_companies
filter mapping/grouping/costs, contacts polling/pending/resume/enrich/failure, match
envelope/ranking, send preview/confirm/duplicate/resend, atomic `/data` writes,
descriptor/skill).

---

## D172 — Live Hirebase contacts contract: `hirebase_contacts` tool (`/v2/jobs/contacts`, `/v2/contacts/reveal`) and the `hirebase` skill rename (Stream 6 of D151, risk 3)

*2026-12-24*

**Decision.** The live Hirebase API does **not** dispatch contacts through
`hirebase_insights` + `task_type`: `POST /v2/jobs/insights` rejects `task_type` with 422
`extra_forbidden` (verified live 2026-12-24), and the docs define the Hiring Manager API
at `POST /v2/jobs/contacts` with required `job_id` (plus optional `functions`,
`relationships`, `exclude`, `reveal_email`, `reveal_phone`) returning a
`contacts_extraction` task, and Reveal Contact at `POST /v2/contacts/reveal` with
required `linkedin_url` (plus `name`, `reveal_email` default true, `reveal_phone`)
returning an `enrich_contact` task. Per D151 risk 3, `provider-hirebase` gains a
sixteenth tool **`hirebase_contacts`** (input validates the union of both shapes, routes
`job_id` → `/v2/jobs/contacts` and `linkedin_url` → `/v2/contacts/reveal`; submits post
`measures.usd = 0.0` because pricing settles when the task finishes; output is the task
object with `id`/`type`/`state`). `jobs_get_contacts` calls `hirebase_contacts` and
polls `hirebase_task_status`; `enrich:true` calls `hirebase_contacts` with
`linkedin_url` + `reveal_email:true` per top contact (an `enrich_contact` task), not a
non-existent `enrich_contact` endpoint on insights. Live pricing (docs, confirmed by the
Free account's `hiring_manager_free_lookups` counter): Free accounts get **5 free
lookups**; paid plans use included Hiring Manager runs then **$0.30** per run that finds
at least one contact; work-email reveal **$0.05** each and phone reveal **$0.40** each
when found; no contact found or failed task costs nothing. The D151 "$0.01 insights call"
assumption is superseded. The same decision also renames the Hirebase bundled skill
`jobs` → `hirebase` (`crates/provider-hirebase/SKILL.md` trimmed to the sixteen tools,
meters/costs and privacy/error rules; the job-hunt workflow now lives only in the combo's
`jobs` skill) and updates the descriptor/entry/skill tests and docs to 16 tools.

**Why.** Keys and hosts stay in the Hirebase dependency (the combo has none), and the
live endpoint/task-type split matches Hirebase's published API; keeping one tool with two
documented modes avoids two near-duplicate catalog entries for the same Hiring Manager
meter.

**Refs.** D130, D151, D171; `crates/provider-hirebase/src/{lib,tools}.rs`;
`crates/provider-hirebase/SKILL.md`; `docs/keys-needed.md`; `spec/glossary.md`.

**Tests.** `cargo test -p atomic-router-provider-hirebase --lib` (29 tests, including
`contacts_request_routes_job_and_reveal_modes`: both modes, defaults, validation errors);
`cargo test -p atomic-router-provider-jobs --lib` contacts tests.

---

## D173 — `provider-jobs` live smoke record (Stream 6 of D151)

*2026-12-24*

**Result.** Live smoke on a temporary router instance (fresh temp managed dir/database,
ephemeral loopback ports, `plugins.default = []`, `catalog_check_interval_s = 0`,
`ATOMIC_ROUTER_GITHUB_BASE_URL` pointing at a loopback GitHub stub that redirects
`/aimlapi/atomic-router/releases/latest` to `v0.1.0` and serves the locally built wasms).
Installing `atomic_router_provider_jobs.wasm` as a local wasm resolved its three key-form
GitHub dependencies transitively as `github:aimlapi/atomic-router:v0.1.0:*` (all
`active`, `missing_dependencies = []`). Keys were set per dependency plugin and
`atomic-mail`/`jev` refreshed (mail 14 entries, jev includes `jev-latest`):

- `jobs_profile {"action":"get"}` → `is_error:false`, empty skeleton, 15 missing fields,
  `next_question` "What is your full name?" (free).
- `jobs_find_companies {"estimate":true,"filters":{"work_arrangement":"Remote",
  "locations":[{"country":"Germany"}]},"limit":5}` → `estimate = {would_bill:5,
  usd:0.025, matching_jobs:null}`, `costs.total_usd = 0.0` (free `hirebase_estimate`).
- `jobs_create_resume {"action":"save", ...}` → valid synthetic resume saved to
  `/data/resume.md` + `/data/resumes/smoke-job.md` (free).
- `jobs_send_resume` without `confirm` → `is_error:true` preview `{to:
  "test-agent@atomicmail.ai", subject:"atomic-router provider-jobs smoke test",
  attachment:{filename:"resume.md",bytes:333}, resume_hash:d16c6d5c…}`; with
  `confirm:true` → `{"status":"sent","message_id":"M3a9f81ec6a76842b7f1df2f0","to":
  ["test-agent@atomicmail.ai"]}`, `costs.total_usd = 0.0` (1 Atomic Mail message, free);
  a second identical call returned `is_error:true` `duplicate:true` with the previous
  send and sent nothing.
- `jobs_match` (one job object `smoke-job` + resume, model `jev-latest`) → one Jev
  decision call: `fit_smoke-job` score 1.84 (confidence 0.82), `must_smoke-job_1` Rust
  0.64, `must_smoke-job_2` Distributed systems 0.08; usage 615 input / 62 output tokens;
  record `cost_usd = 0.00002583` (< $0.001).
- `jobs_find_companies {"query":"rust backend engineer","limit":1}` → 1 job
  (`6b291b8a382dd767c3aef3c9`, Crossing Hurdles, Backend Developer), `cost_usd = 0.005`.
- `jobs_get_contacts {"job_id":"6b291b8a382dd767c3aef3c9","wait_ms":50000}` →
  `hirebase_contacts` task `610ada9d-24b5-4727-bed0-388014266601` (contacts_extraction)
  finished with 3 contacts (Founder/hiring_manager, two recruiters; LinkedIn URLs,
  relationship, function, reason); cached re-submit returned in 2.9 s; 1 of the 5 Free
  Hiring Manager lookups used (`free_lookups_left = 4`), `cost_usd = 0.0` (the D151
  `$0.01` insights charge did not apply; see D172). Nested attempts were recorded on the
  same request (e.g. `jobs_get_contacts` attempt 0 + `hirebase_contacts`/`hirebase_task_status`
  attempts 1..n).
- Live spend: Hirebase 1 job **$0.005** (jobs meter 26→27/1,000), Jev 615 input tokens
  **$0.00002583**, Atomic Mail self-send **$0.00** (1 of 100/day), Hiring Manager
  **$0.00** (1 of 5 free lookups); total **$0.00502583**. A first pass with unrefreshed
  `atomic-mail`/`jev` produced `unknown_entry` and `unknown_model` errors and no charge.

**Refs.** D148, D151, D171, D172; `crates/provider-jobs/*`;
`crates/provider-hirebase/*`; `skills/jobs/SKILL.md`.

**Tests.** Conformance on the jobs wasm with the three `--dep` local wasm mappings:
`golden_fixtures`, `describe` (1054 ms), `contract`, `descriptor`, `sync`, `install`,
`opaque_tool_call: entry=jobs_profile` (7 ms), `error_return`, `dependencies` (3 resolved),
`call_plugin`, `budgets` all pass.


---

## D175 — Four bundled router skills embedded: MCP instructions and default system prompt (Stream 9 of D153)

*2026-12-24*

**Decision.** `crates/mcp/src/skills.rs` embeds the four router-bundled `SKILL.md` files
under owner `router` (not `skills` rows, D104): `atomic-router`,
`atomic-router-plugins`, `atomic-router-security` and `add-a-plugin` — 32,856 bytes total
(≤ 40 KiB, asserted by unit test), four unique frontmatter names, URIs
`skill://router/<name>/SKILL.md`. The MCP `instructions` (`crates/mcp/src/server.rs`) name
the four skills and `search_tool`; the default system prompt
(`crates/config/src/schema.rs::default_system_prompt_text`, 388 chars ≤ the 400-char test)
names all four, the `skill://router/<name>/SKILL.md` URI shape and `search_tool`.
Integration tests `p4_mcp_skills` and `p6_bundled_skills` now expect 5 skills/5 resources
(the four bundled plus the fixture plugin skill) and read the two new bundled skills over
MCP (`resources/read`).

Content drift fixed in the same change: `skills/atomic-router/SKILL.md`'s plugin-skill URI
example now uses the renamed `hirebase` skill (`skill://local_atomic_router_provider_hirebase/hirebase/SKILL.md`);
`skills/atomic-router-plugins/SKILL.md` and `skills/add-a-plugin/SKILL.md` say sixteen
static Hirebase tools (D172), not fifteen.

**Why.** D153's four-skill budget and prompt/instructions mention is the last piece of the
design that lived only in the docs; embedding the files makes `skills/list` return the
four guides every connection sees.

**Refs.** D41, D47, D104, D153, D172; `crates/mcp/src/{skills,server}.rs`;
`crates/config/src/schema.rs`; `skills/*/SKILL.md`; `spec/data-shapes.md` §7.

**Tests.** `cargo test -p atomic-router-mcp -p atomic-router-config --lib` (bundled count 4,
URIs, unique names, ≤ 40 KiB; default prompt names the four + `search_tool`);
`cargo test -p atomic-router --test p4_mcp_admin --test p6_lifecycle`.

---

## D176 — Final truth pass: ADR bounds, ledger references, conformance network coverage and store test cleanup (Stream 9)

*2026-12-24*

**Decision.** Closing documentation pass over the merged tree: ADR upper bounds in
`docs/architecture.md`, `docs/vision.md`, `README.md` and `llms.txt` move to D1–D178 and
`spec/data-shapes.md` to D79–D178; `spec/implementation-plan.md`'s header records the
implementation streams (D154–D174) and final integration (D175–D178); stale "closed
(Q1–Q80)" ledger wording in `docs/vision.md`, `spec/README.md` and `AGENTS.md` becomes
Q1–Q87 answered; `spec/implementation-plan.md`'s conformance note matches the test
(eight shipped plugin wasms, `run_with_dependencies` with the `jobs` dependency map).
`crates/conformance/tests/run_network_plugins.rs` now runs the kit over all eight shipped
provider wasms (adds `atomic-mail`, `jev`, `jobs` to the previous five) with the jobs
dependency map. `crates/store/src/plugins.rs` tests drop the unused
`AtomicU64`/`Ordering` imports and dead `COUNTER` static so `clippy -D warnings` is green.
No provider behavior changed.

**Why.** After nine parallel streams, the docs' bounds and the conformance test's plugin
list were the remaining cross-stream drift; the gate must run on the same inputs it
describes.

**Refs.** D147–D174; `docs/{architecture,vision,decisions}.md`; `spec/{data-shapes,implementation-plan,README}.md`;
`AGENTS.md`; `README.md`; `llms.txt`; `crates/store/src/plugins.rs`;
`crates/conformance/tests/run_network_plugins.rs`; `skills/*/SKILL.md`.

**Tests.** The full sequence in D177.

---

## D177 — Final integration gate: full verification sequence green (Stream 9)

*2026-12-24*

**Result.** From this tree (base `d76ed6a` plus D175–D178 commits):
`cargo fmt --check` clean; `cargo clippy --workspace <11 guest exclusions> -- -D warnings`
clean; `cargo check --workspace --all-targets <exclusions>` clean; all ten
`wasm32-wasip2` release builds succeeded — `atomic_router_test_plugin.wasm` 279,535 B,
`atomic_router_test_dep_plugin.wasm` 206,206 B, `atomic_router_provider_aimlapi.wasm`
861,134 B, `_openrouter.wasm` 494,168 B, `_fal.wasm` 542,019 B, `_monid.wasm` 501,696 B,
`_hirebase.wasm` 909,631 B, `_atomic_mail.wasm` 431,008 B, `_jev.wasm` 392,837 B,
`_jobs.wasm` 895,834 B.

Provider host unit tests (7 lines): openrouter 23, fal 24, monid 33, hirebase 29,
atomic-mail 25, jev 19, jobs 25 — 178 passed, 0 failed. Workspace tests (host crates):
283 passed, 0 failed across 51 test binaries (p0 6, p1 11, p2 14, p3 17, p4 14, p5 19,
p6 5, p7_system_prompt 9, p7_admin_ui 5, p8 14, p9 7, p10 4, p11 7, p12 8, p13 9,
workspace_deps 1, plus unit tests and the conformance crate's two integration tests).
`cargo test -p atomic-router-conformance`: 5 unit + `run_network_plugins` 1 (all eight
shipped wasms, ~19 s) + `run_test_plugin` 1 = 7 passed, 0 failed. UI:
`cd ui && npm ci && npm run build && npm run typecheck` clean; `ui/dist` rebuilt
byte-identically to the committed output (no diff).

**Why.** The acceptance gate for the public tag: every command in AGENTS.md is the
sequence in `spec/implementation-plan.md`, run in order from the merged tree.

**Refs.** `spec/implementation-plan.md` "Verification commands"; `AGENTS.md`.

---

## D178 — Live smoke on the v0.1.0 default plugin list (Stream 9)

*2026-12-24*

**Result.** Router built from this tree (`target/release/atomic-router`), temporary managed
dir/database, loopback ports 19787/19788/19789, `catalog_check_interval_s = 0`,
`ATOMIC_ROUTER_GITHUB_BASE_URL=http://127.0.0.1:18990` pointing at a loopback release stub
serving `/aimlapi/atomic-router/releases/download/v0.1.0/<asset>` from
`target/wasm32-wasip2/release`, `[plugins] default` = the eight GitHub ids at `v0.1.0`
(D152) — no real GitHub tag exists yet.

- **Boot:** 8 asset fetches; `admin_plugins_list` → 8 `active`, contract
  `atomic-router:provider@0.2.0`; `catalog_ttl_s` 86400 for aimlapi, openrouter, fal,
  monid, atomic-mail, jev and 0 for hirebase and jobs; jobs declares three dependencies
  (`hirebase`, `atomic-mail`, `jev`), `missing_dependencies: []`, `sync_error: null`.
- **Keys + dynamic catalogs** (`admin_settings_set` with dev-vault keys, then
  `admin_plugins_refresh`; all free read-only listing syncs, `status = active`,
  `sync_error = null`): atomic-mail 0.89 s → 14 `mail_*` entries; jev 0.44 s → 5 models
  (2 aliases + 3 versioned ids); aimlapi 2.67 s → 448 models + 987 entries (8 static +
  979 `aimlapi_tools_*`); openrouter 0.83 s → 532 models (489 chat + 43 embedding); fal
  39.66 s → 1,504 entries (8 curated + `fal_schema` + 1,495 dynamic; the live list grew
  by 2 endpoints since D157's 1,493); monid 110.5 s → 5,210 entries (8 static + 5,202
  dynamic). Total catalog: **985 models** (chat 852, embedding 58, audio_tts 24,
  audio_stt 24, decision 17, realtime 10) and **7,737 tool/media entries** (aimlapi 987,
  monid 5,210, fal 1,504, hirebase 16, atomic-mail 14, jobs 6; kinds tool 6,228 / media
  1,509).
- **MCP:** `initialize` instructions name the four bundled skills and `search_tool`;
  `skills/list` → **8 skills**: the four router-bundled (`skill://router/atomic-router`,
  `atomic-router-plugins`, `atomic-router-security`, `add-a-plugin`) plus plugin-owned
  `atomic-mail`, `hirebase`, `jobs`, `monid`; `search_tool` finds the six `jobs_*` tools.
- **Calls:** `jobs_profile {"action":"get"}` → ok, empty skeleton, 15 missing fields,
  `next_question` "What is your full name?", record `01a2a94a-a94b-73e4-a98d-d1f700d34c78`,
  cost **$0.00**. Jev noul: `POST /v1/decisions` with model `jev-latest`, one `noul`
  question `must_smoke_1` → `{"answers":[{"noul":0.98,"question_id":"must_smoke_1",
  "type":"noul"}],"usage":{"input_tokens":352,"output_tokens":24,"cached_input_tokens":0,
  "measures":{"requests":1}}}`, record `01a2a94a-a9f4-7059-9e29-4b735b12d83a`,
  `cost_usd = 0.000014784` ($0.042/M × 352 input tokens; < $0.001). Atomic Mail self-send:
  `mail_send_email` to `test-agent@atomicmail.ai`, subject "atomic-router v0.1.0 final
  smoke" → `{"status":"sent","message_id":"Mdf77575dd2d6a4a71c0fdc15","to":
  ["test-agent@atomicmail.ai"]}`, record `01a2a94b-1b05-7395-b4c9-f43a047c0ed2`, cost
  **$0.00** (1 of the 100/day quota). Optional Hirebase upload: `hirebase_embed_resume
  {"text": …}` → MCP `isError: true`, `{"error":{"code":"limit_exceeded","message":
  "You've reached your plan's included usage of 0 for this period. Upgrade at
  /v2/billing/portal to continue."}}` (the Free plan includes 0 resume embeds, D151);
  record `01a2a94b-343f-7516-a2c7-4195d3f8d24f`, status `error`, cost **$0.00**.
- **Live spend: $0.000014784 total.** Records summary: 4 requests, tokens_in 352,
  tokens_out 24, `cost_usd = 0.000014784`; by plugin: jobs 1/$0, jev 1/$0.000014784,
  atomic-mail 1/$0, hirebase 1/$0. Router and stub stopped afterwards.

**What still blocks the public tag** (manager actions): flip `aimlapi/atomic-router` from
private to public; run the release workflow so the `v0.1.0` assets exist (8 wasms, 3
binaries, `install.sh`, `SHA256SUMS`); commit/tag `v0.1.0` and push; then run the real
one-liner `curl … install.sh | sh` acceptance against the public release (not runnable at
this tree because no tag or public release exists yet).

**Refs.** D147–D153, D154–D174; `config/default.toml`; `crates/provider-*`; `skills/*/SKILL.md`.

**Tests.** Live smoke (never in CI); the hermetic versions are `p11_dynamic_catalogs`,
`p12_dependencies`, `p13_distribution` and the conformance network-plugin test (D177).

## D179 — Release binary matrix: `x86_64-apple-darwin` cross-built on `macos-latest` (`macos-13` retired)

*2026-12-24*

**Context.** The `v0.1.0` Release workflow's
`binary (atomic-router-x86_64-apple-darwin.tar.gz)` job stayed queued forever: the
`macos-13` hosted runner image was retired in December 2025. D170's matrix mapped
`macos-13` → `x86_64-apple-darwin`.

**Decision.** The `x86_64-apple-darwin` matrix entry now uses `os: macos-latest`
(arm64) and cross-compiles via the existing
`rustup target add ${{ matrix.target }}` + `cargo build --release --target
${{ matrix.target }} -p atomic-router` + `tar -czf ... -C target/${{ matrix.target }}/release
atomic-router` steps. The three assets (`atomic-router-x86_64-unknown-linux-gnu.tar.gz`,
`atomic-router-aarch64-apple-darwin.tar.gz`, `atomic-router-x86_64-apple-darwin.tar.gz`),
the `wasm` job and the `release` job are unchanged; no other workflow job used a retired
runner (`macos-latest` and `ubuntu-latest` only). Verified locally on the arm64 Mac:
`rustup target add x86_64-apple-darwin`, `cargo build --release --target
x86_64-apple-darwin -p atomic-router` succeeds and `file` reports Mach-O 64-bit x86_64.
The `v0.1.0` tag is re-pointed at this fix before any release is published.

**Refs.** D170, D152; `.github/workflows/release.yml`.

**Tests.** Local cross-build + `file` + `tar -tzf`; YAML parse of
`.github/workflows/release.yml`; `cargo fmt --check`.

## D190 — `admin_connect_info` (`GET /connect`): bound URLs, client key rule, snippets, no secret values

*2026-12-25*

**Context.** A person connecting Freehand to the running router failed because nothing in
the UI or API said which API key to paste or which base URL/MCP endpoint to use. Data and
MCP accept any key or none unless `[auth] data_tokens` is set (D15, D136), so the gap was
presentation, not auth.

**Decision.** Add the 20th admin op `admin_connect_info` — REST `GET /connect`, MCP
`admin_connect_info` (the existing 19 unchanged) — returning:
`{version, data_url, mcp_url, admin_url, ui_url, admin_token_path, client_key: {mode:
"any"|"required", sample: "atomic-router-local", note, required_keys_count}, models:
{chat, realtime, decision, audio_tts, audio_stt, embedding} (counts), counts: {plugins,
tools}, skills_uri: "skill://router/atomic-router/SKILL.md", snippets: {freehand,
claude_code, cursor, openai_sdk, mcp}}`. URLs are derived from the listener addresses the
router actually bound (port 0 resolved by the OS; wildcard binds map to loopback
`127.0.0.1` / `[::1]`): `data_url` is `http://<data addr>` (no `/v1`), `mcp_url` is
`http://<mcp addr>/mcp`, `admin_url` is `http://<admin addr>/api/v1/admin`, `ui_url` is
`http://<admin addr>/`. `mode` is `"required"` iff `[auth] data_tokens` is non-empty and
`required_keys_count` is its length; `sample` is always the non-secret
`atomic-router-local`, and in required mode `note` tells the client to replace it with a
configured token. Snippets use the bound URLs and the sample: Freehand
(`api_base: <data>/v1`, `api_key`, `mcp_url`), Claude Code (`ANTHROPIC_BASE_URL`,
`ANTHROPIC_AUTH_TOKEN`, plus export lines), Cursor (`base_url`, `api_key`, MCP url +
`Authorization: Bearer <sample>`), OpenAI SDK (`base_url`, `api_key`, Python and Node
code), generic MCP (`mcpServers` config with URL + Authorization header and pretty JSON).
No secret value is ever returned, over REST or MCP: the admin token appears only as
`admin_token_path` (the UI is already bearer-authenticated and shows the path + a
`cat <path>` copy command), and `[auth] data_tokens` entries appear only as the count.

**Why.** One authenticated introspection op gives the UI, the CLI and agents the same
truth without duplicating config parsing; returning the token value would leak it onto
the any-key MCP plane (D79), so path-only is both sufficient locally and safe remotely.

**Refs.** D15, D79, D136; `spec/data-shapes.md` §6 (`ConnectInfo`, op 20).

**Tests.** `crates/atomic-router/tests/p16_connect.rs`, `p4_admin_all_ops_parity`.

## D191 — Admin UI Connect page, first-run Overview guidance and Login token hint

*2026-12-25*

**Decision.** The embedded SPA gains a top-level **Connect** page (`/connect`, second in
the sidebar with brand emphasis, linked from Overview and Login) that renders
`admin_connect_info`: the OpenAI/Anthropic/MCP/admin/UI URLs with copy buttons, a
plain-language client key card (`any key accepted — paste atomic-router-local`, or the
`required` state with the key count and masked placeholders), copyable per-client
snippets (Freehand, Claude Code, Cursor, OpenAI SDK Python/Node, generic MCP JSON), the
admin token path with a `cat <path>` copy command (never the token value, D190), and the
bundled skill URIs. Overview shows a first-run **Get started** card (connect an agent,
install a plugin, add provider keys) whenever no plugin is installed or a required
setting is unset, plus a persistent "Connect a client" header action. Login keeps the
`cat ~/.atomic-router/admin.token` copy hint and points at Connect after sign-in.

**Why.** The failed connection was a discoverability failure: the first screen (Overview)
and the first action (adding a client) should answer "what URL and what key" without
reading the repository docs.

**Refs.** D131, D132, D190; `ui/src/pages/Connect.tsx`, `ui/src/pages/Overview.tsx`,
`ui/src/pages/Login.tsx`, `ui/src/components/Layout.tsx`.

**Tests.** `p7_admin_ui` bundle/route checks buffered in `p7_admin_ui.rs`;
`crates/atomic-router/tests/p16_connect.rs`.

## D192 — `atomic-router connect` CLI subcommand

*2026-12-25*

**Decision.** Add `atomic-router connect` (global `--config` accepted). It prints a short
copy-paste summary: version, data/OpenAI/Anthropic/MCP/admin REST/admin UI URLs, admin
token path and `cat` command, the client API key mode/note, a catalog line when live,
one snippet per client (Freehand, Claude Code, Cursor, OpenAI SDK Python/Node, generic
MCP) and `skill://router/atomic-router/SKILL.md`. It first tries the running router's
`GET /api/v1/admin/connect` with `<managed_dir>/admin.token` (800 ms timeout) to print
actual bound URLs and counts; when unreachable (or `listen.admin` is port 0) it falls
back to URLs from `config.toml` and prints a note to start the router (or open the admin
UI Connect page) for live values. It never prints the admin token or data token values.

**Why.** Terminal users and scripts can get the same connection details as the UI
without opening a browser; reusing the admin op avoids a second copy of the snippet
strings.

**Refs.** D190; `crates/atomic-router/src/main.rs` (`Command::Connect`),
`crates/atomic-router/src/lib.rs` (`connect`, `fetch_connect_info`),
`crates/control/src/connect.rs` (`render_connect_summary`).

**Tests.** `p16_connect_cli_summary_live_and_fallback`.

## D180 — Busy listener port falls back to an OS-assigned port on the same host; CLI listener overrides

*2026-12-25*

**Context.** A real user reported that `atomic-router` fails at boot with `bind data listener
127.0.0.1:8787: Address already in use` when another process holds one of the `[listen]`
ports. Port `0` already worked (`[listen]` validation accepts it and the readiness line
prints the bound addresses), but a non-zero busy port aborted startup.

**Decision.** The composition root binds each listener through `bind_listener(name,
configured)` (`crates/atomic-router/src/lib.rs`): it tries the configured `host:port`; on any
bind failure (busy port, privileged port, unresolvable host) it logs a WARN naming the
listener, the configured address, the bound address and the OS error, then binds the same
host on port `0` (OS-assigned). If the fallback bind also fails, boot fails with both
addresses named. Every self-reference uses the actual bound addresses, which are unchanged
in the readiness line (`listening data=<addr> mcp=<addr> admin=<addr>` on stderr): the
default system-prompt MCP URL is derived from the bound MCP listener, the MCP Host allowlist
from the bound MCP IP, the non-loopback WARNs from the bound addresses, and the admin UI
uses relative URLs only. New global CLI flags `--data-addr`, `--mcp-addr`, `--admin-addr`
(`host:port`) override `[listen]` for one run; `Config::apply_listen_overrides`
(`crates/config/src/schema.rs`) applies them in memory and re-validates with the same rules
as `[listen]` (non-empty host, port `0..=65535`, no duplicate non-zero address), naming the
CLI flag in errors. Overrides are not written back to `config.toml` and are not stored in
the service unit.

**Refs.** D82, D105, D129, D135, D136; `crates/atomic-router/src/{main.rs,lib.rs}`,
`crates/config/src/schema.rs`, `spec/data-shapes.md` §2.

**Tests.** `p14_boot_busy_port_falls_back_and_admin_is_reachable` (occupied data port →
another port on 127.0.0.1, fallback WARN, admin `/healthz` 200 on the actual address),
`p14_data_addr_override_zero_works_and_avoids_fallback`,
`p14_cli_addr_overrides_are_validated_like_config`; config unit tests
`listen_overrides_apply_and_validate_like_config`.

## D181 — `--help` documents config discovery, listeners, readiness line, flags and the service subcommands

*2026-12-25*

**Context.** `--help` only listed `--config`, `--version` and `rotate-admin-token`. Users
could not discover where the config lives, what the default ports are, that port `0` or a
busy port yields the actual addresses in the readiness line, or how the service commands
work.

**Decision.** `crates/atomic-router/src/main.rs` carries a long help (`long_about` +
`after_help`/`after_long_help`): config discovery (`--config`, default
`~/.atomic-router/config.toml`, first-run default config written, key errors fail boot),
`[listen]` ports with defaults (`127.0.0.1:8787/8788/8789`), port `0` = OS-assigned, busy
port → WARN + OS-assigned fallback and the actual addresses in the readiness line, the
readiness line on stderr (`listening data=<addr> mcp=<addr> admin=<addr>`), `--version`,
`rotate-admin-token`, the `--data-addr`/`--mcp-addr`/`--admin-addr` overrides, and the
`service install|uninstall|status|start|stop|restart` subcommands with the macOS/Linux
mechanisms and log paths. (`connect` is added by its own branch and is not present on this
branch; its help doc lands with it.) Examples end the help. Each
subcommand and flag has a user-facing doc comment.

**Refs.** D180, D182; `crates/atomic-router/src/main.rs`.

**Tests.** `help_documents_config_ports_readiness_and_service` (unit) and
`p14_help_documents_config_ports_readiness_and_service` (binary `--help` output);
`cargo run -- --help` inspected.

## D182 — `atomic-router service install|uninstall|status|start|stop|restart` (launchd / systemd user unit)

*2026-12-25*

**Context.** `install.sh` left the binary installed but not running; users had to start the
router by hand and re-start it after every login. `docs/self-hosting.md` only described a
hand-written system unit.

**Decision.** New `crates/atomic-router/src/service.rs` adds the `service` subcommand.
`--config` is resolved like the router (default `~/.atomic-router/config.toml`); `install`
first loads the config through the existing bootstrap, writing the embedded default config
when missing and creating the managed dirs, and stores the canonical absolute config path
plus the canonical `current_exe` path in the unit. macOS: LaunchAgent
`~/Library/LaunchAgents/com.aimlapi.atomic-router.plist` (Label `com.aimlapi.atomic-router`,
`ProgramArguments = [exe, --config, abs_config]`, `RunAtLoad`, `KeepAlive`,
`StandardOutPath`/`StandardErrorPath` under `~/.atomic-router/logs/`), installed with
`launchctl bootout` (idempotent, ignored) → `launchctl bootstrap gui/<uid> <plist>`
(fallback `launchctl load -w` when bootstrap fails) → `enable gui/<uid>/<label>` →
`kickstart -k gui/<uid>/<label>`. Linux: systemd **user** unit
`~/.config/systemd/user/atomic-router.service` (`ExecStart=<exe> --config <abs_config>`,
`Restart=on-failure`, `WantedBy=default.target`, output appended under
`~/.atomic-router/logs/`), installed with `systemctl --user daemon-reload` and
`systemctl --user enable --now atomic-router.service`, then prints the
`loginctl enable-linger $USER` hint. Other OSes fail with a clear message. `status` reports
installed/not from the unit file and running/not via `launchctl print gui/<uid>/<label>` /
`systemctl --user is-active --quiet atomic-router.service`, plus the unit path and log dir.
`start`/`stop`/`restart` require the unit; stop boots the job out (macOS) or stops the unit
(Linux) and keeps it installed; `uninstall` boots out, removes the unit file and leaves
config and data. Unit generation is pure and unit-tested (`launch_agent_plist`,
`systemd_unit`).

**Refs.** D45, D71, D152, D180; `crates/atomic-router/src/service.rs`,
`crates/atomic-router/src/main.rs`.

**Tests.** `p14_launch_agent_plist_contents`, `p14_systemd_unit_contents`,
`p14_macos_service_install_status_uninstall_with_launchctl_shim` (temp HOME + fake
`launchctl` on PATH), `p14_linux_service_install_status_uninstall_with_systemctl_shim`
(temp HOME + fake `systemctl` on PATH).

## D183 — `install.sh`: step progress + download progress bar, service auto-install (`ATOMIC_ROUTER_NO_SERVICE=1` opts out)

*2026-12-25*

**Context.** A real user reported `install.sh` gives no progress feedback while
downloading/verifying/installing, and after installation the router was neither running nor
started at login.

**Decision.** `install.sh` prints clear step lines on stdout (`Downloading <asset> ...`,
`Downloading SHA256SUMS ...`, `Verifying checksum ...`, `Installing atomic-router to
<path> ...`, `Starting service ...`) and uses `curl --progress-bar` when stderr is a
terminal (`[ -t 2 ]`), falling back to the plain lines when piped (pipe-safe for `curl |
sh`); checksum verification stays fail-closed and the install stays atomic and idempotent.
After installing the binary it runs `"$bin" service install` by default (starts now and on
every login, using the default config path; D182), prints `service status`, the log
directory `~/.atomic-router/logs/` and the `atomic-router service uninstall` command. If
service install fails (e.g. a container without launchd/systemd) it prints the manual
start and `service install` commands and continues with exit 0.
`ATOMIC_ROUTER_NO_SERVICE=1` skips the service step entirely and prints how to start or
install the service later.

**Refs.** D152, D182; `install.sh`.

**Tests.** `p13_install_reports_progress_steps_and_installs_service`,
`p13_install_no_service_env_skips_service_install`,
`p13_install_service_failure_prints_manual_command_and_continues`; `shellcheck install.sh`.

---

## D184 — Keyless no-op sync leaves a dynamic catalog due; `missing_settings`, catalog counts (Fix B)

*2026-12-25*

**Context.** A fresh v0.1.0 default install shows only static baselines (aimlapi 12
models, fal 9 entries, monid 8, openrouter 16). Measured: install-time `sync_and_ingest`
ran `sync()` with the required `api_key` unset (a no-op that returns `ok`) and still
applied the descriptor with `synced_at = now` (D155), so the TTL loop skipped the plugin
for `catalog_ttl_s = 86400`; `admin_settings_set` did reset `synced_at = 0` (D155) but
only the next `catalog_sync_loop` tick could act on it (up to 60 s) and the admin UI
showed "synced 0 s ago" with no hint that a key was required.

**Decision.**
- `catalog::refresh::sync_and_ingest` checks `missing_required_settings(db, key)`
  (declared settings with `required = 1`, operator `value IS NULL` and no default). When
  non-empty it does not call `sync()` at all: `synced_at` is left unchanged (0 after a
  keyless install → still due), `sync_error` is cleared, and the plugin row is returned.
  `admin_plugins_refresh` on such a plugin is a 200 no-op with `synced_at` unchanged.
- Admin `Plugin` JSON gains three computed-on-read fields: `missing_settings: [string]`
  (sorted names above, `[]` when satisfied), `models_count` and `entries_count` (catalog
  rows currently stored for the plugin). `plugin_json` takes the precomputed values so
  `admin_plugins_list` scans settings/models/entries once per call.
- Settings that have a default or an operator value count as satisfied; the check is
  host-side, so every provider gets the same behavior without a contract change.

**Why.** The no-op is deterministic from the descriptor and settings, so the host can
skip a pointless wasm call and keep the plugin due instead of mislabeling it synced;
`missing_settings` gives the UI and MCP clients an exact "Needs api_key" signal, and the
counts let the UI show what a sync produced.

**Refs.** D147, D149, D155; `crates/catalog/src/refresh.rs`;
`crates/control/src/plugins.rs`; `spec/data-shapes.md` §2, §6.

**Tests.** `cargo test -p atomic-router --test p11_dynamic_catalogs --test p7_admin_ui`.

---

## D185 — `admin_settings_set` wakes the background sync loop; in-flight setting changes stay due (Fix B)

*2026-12-25*

**Decision.** `admin_settings_set` on a dynamic plugin (`catalog_ttl_s > 0`) still sets
`synced_at = 0` and additionally notifies the background `catalog_sync_loop` through a
`tokio::sync::Notify` shared between `Control` (`OnceLock<Arc<Notify>>`, installed by the
composition root; `Control::new` signature unchanged) and `spawn_catalog_sync_loop`. The
loop `select!`s its ticker against the notify and runs `sync_stale_plugins` immediately;
the settings call returns before the sync starts, and the pass keeps its existing
guards: per-plugin single flight (`plugin_lock`), lifecycle mutex, `catalog_ttl_s > 0`
due check, and `sync_ms`. `[limits] catalog_check_interval_s = 0` still disables the loop
and therefore the wake. `admin_plugins_refresh` remains the explicit "Sync now" path and
is unchanged. If a setting changes while a sync is in flight, `sync_and_ingest` compares
the plugin's operator setting values before and after `sync()`/`describe()` and applies
the descriptor with `synced_at = 0` when they differ, so the next pass (the stored notify
permit) re-syncs the new configuration instead of waiting a full TTL.

**Why.** Waking the loop keeps the TTL/staleness contract as the single source of truth
(one due-check, one single-flight path, `sync_error` semantics untouched) while making
"paste key → full catalog" start immediately rather than waiting up to 60 s; the
in-flight guard closes the race where a slow old-key sync would otherwise overwrite the
reset.

**Refs.** D147, D155, D184; `crates/catalog/src/refresh.rs`;
`crates/control/src/{lib,settings}.rs`; `crates/atomic-router/src/lib.rs`;
`spec/data-shapes.md` §2, §6.

**Tests.** `p11_dynamic_keyless_noop_then_background_ttl_sync`,
`p11_dynamic_setting_change_wakes_sync_and_refresh_still_works` (3600 s tick: entries
appear within 20 s of setting the key without `admin_plugins_refresh`; refresh still
syncs).

---

## D186 — Admin UI catalog sync states, "Sync now" progress, settings-save feedback and live verification (Fix B)

*2026-12-25*

**Decision.** The admin SPA derives a `CatalogState` per plugin from the D184/D186
fields (`catalogState`): `static` (`catalog_ttl_s = 0`), `needs-settings`
(`missing_settings` non-empty), `failed` (`sync_error`), `syncing` (`synced_at = 0` with
no error) or `synced`.

- **Plugins list.** Dynamic plugins with a missing required setting show the prominent
  amber "Needs api_key — set the key to sync the full catalog" block with a "Set api_key →"
  link to `/plugins/<id>?tab=settings`; syncing shows a spinner and "Syncing…"; synced
  and static rows show `N models · M entries`, last sync relative time (timestamp in
  the tooltip) and `sync_error`. The list polls every 1.5 s while any plugin is
  `syncing`.
- **Plugin detail.** `?tab=` selects the initial tab. A `needs-settings` banner explains
  the unset required settings and has an "Open settings" button; a `syncing` banner shows
  elapsed seconds and the slow-sync hint (fal ~44 s, monid ~80 s) and polls every 1.5 s
  until counts appear. The refresh button is labelled "Sync now" for dynamic plugins,
  is wired to `admin_plugins_refresh`, stays disabled/loading while a sync is in flight,
  and the record card adds `Missing settings` and catalog counts.
- **Settings page.** Saving a setting of a dynamic plugin shows "Sync started for
  <slug> — the catalog refreshes in the background" and refetches the plugin list; other
  saves keep the plain "Saved <name>" toast. Settings saved from the detail page toast
  "catalog sync started" and refetch (the detail view then shows `Syncing…`).
- **Live verification (2026-12-25, branch build, fresh temp DB/managed dir, the six
  dynamic provider wasms installed locally with no settings, `catalog_check_interval_s =
  2`, no keys at boot):** baseline after install — aimlapi 12 models/8 entries,
  openrouter 16 models, fal 9 entries, monid 8 entries, atomic-mail 0 entries, jev 3
  models; all six `synced_at = 0`, `missing_settings = ["api_key"]`, `sync_error =
  null`. Six `admin_settings_set` calls (`api_key` from `dev-vault.env`) returned in
  1–2 ms each; with no `admin_plugins_refresh` call the wake syncs them serially, first
  observed full counts at 2.6 s aimlapi **448 models / 982 entries**, 3.15 s atomic-mail
  **14 entries**, 46.51 s fal **1,504 entries**, 47.08 s jev **5 models**, 81.31 s monid
  **5,291 entries**, 84.25 s openrouter **532 models** (all `sync_error = null`,
  `missing_settings = []`). Live upstream catalog drift since D178: aimlapi tools 987 →
  982, monid 5,210 → 5,291; fal/openrouter/atomic-mail/jev unchanged. An explicit
  `admin_plugins_refresh` on jev still syncs (200, `active`, 5.1 s). `cd ui && npm ci &&
  npm run build && npm run typecheck` passes and `ui/dist` is committed with the source.

**Refs.** D174, D184, D185; `ui/src/lib/{types,status,api}.ts`;
`ui/src/pages/{Plugins,PluginDetail,Settings}.tsx`; `ui/dist/**`;
`crates/atomic-router/tests/{p11_dynamic_catalogs,p7_admin_ui}.rs`;
`spec/data-shapes.md` §6; `spec/implementation-plan.md`.

**Tests.** `cargo test -p atomic-router --test p11_dynamic_catalogs --test p7_admin_ui`
(8 + 5 tests); full AGENTS.md verification sequence.

---

## D187 — Aliases merge rows into the target's chain immediately (D72 clarified)

*2026-12-25*

**Context.** D72 defines aliases as a single-step rename map and D105 keeps dangling
aliases; the D18 operator escape hatch relies on aliasing a misnamed model so it joins the
right chain. Whether an alias `X → Y` across providers/model families merges rows, and
when the rename becomes visible, needed confirmation and end-to-end coverage.

**Decision.** Semantics are unchanged from D72 and are locked by tests: `routing.plan`
resolves the incoming model name once (`alias(name)` else `name`), and every `models.name`
is `alias(declared_name)` else `declared_name`, recomputed in the same SQLite transaction
on `set_alias` / `remove_alias` (and applied by `catalog::prepare` on describe/refresh).
Alias `X → Y` renames rows declared `X` to `Y`, so requests for `X` resolve to `Y` and a
request for either name plans the same `(surface, Y)` chain sorted by `sort_price` (D62) —
provider rows from different plugins/families merge and fail over before commit (D56). An
alias may shadow a real model name (the alias wins; the shadowed name stops being
canonical); removing the alias restores the rows' names and splits the chains immediately,
with no refresh or cache invalidation. `aliases_set` still requires an existing canonical
target that is not itself an alias key and `alias != target` (400 `invalid_request`,
`details.field = "target"`); `/v1/models` lists canonical names only and
`?include=aliases` attaches sorted alias names to their target; a dangling alias stays
stored and resolves to `unknown_model` 404 (D105).

**Why.** Records the cross-family chain-merge behaviour the operator relies on without
weakening D72's single-hop validation.

**Refs.** D18, D56, D62, D72, D105, D141; `crates/store/src/aliases.rs`;
`crates/catalog/src/ingest.rs`; `crates/routing/src/lib.rs`; `spec/data-shapes.md`;
`spec/L3-flows/llm-chat-request.md`.

**Tests.** `p15_alias_fallback` (`p15_alias_merges_chains_across_providers_and_removes`,
`p15_alias_shadow_embedding_chain_and_restore`, `p15_alias_rest_mcp_immediate_and_dangling`):
two test-plugin copies with distinct prices, immediate recompute on set/remove, shadowing,
new-name alias, cross-provider chain order/flip, failover provider Y → row X,
`/v1/models?include=aliases`, dangling `unknown_model`, costs/records/`by_plugin`, REST +
MCP parity.

---

## D188 — In-band provider stream error before commit fails over (amends D56, D81, D109)

*2026-12-25*

**Context.** A provider stream whose first event is `finish` with `reason = "error"` (and
an error object, provider-contract.md) arrives before any client frame was written. The
streaming chat loop previously encoded it directly as an in-protocol error even when the
commit point (first response event written to the client) had not been reached and further
targets remained in the chain, contradicting D56.

**Decision.** In `ingress`'s streaming chat attempt loop, a provider `finish` error event
while `committed == false` is a pre-commit failure (`AttemptFailure::ProviderEvent
{code, message}`): the attempt is discarded, its row has `status = error`, `http_status =
NULL` (no HTTP status was observed; D109), `error_code`/`error_message` from the event and
any usage/cost it reported, and the next chain target is tried. If the chain is exhausted
before commit, last-failure-wins (D81) maps it to `provider_error` with HTTP 502 (the
provider supplied no status) and the event's code/message unchanged. Once any client
frame has been written the commit point holds: the event is encoded in-protocol and the
stream ends, with no failover (D67). Other pre-commit failures (HTTP/provider error,
connect error, `first_event_ms` timeout, trap, protocol) are unchanged.

**Why.** Commit-point failover must cover every upstream failure that occurs before a
client event; an immediate error event is one of them.

**Refs.** D56, D59, D67, D81, D109; `crates/ingress/src/{attempts.rs,tool_loop.rs}`;
`spec/provider-contract.md`; `spec/data-shapes.md`; `spec/L3-flows/llm-chat-request.md`;
`docs/architecture.md` §7/§11.

**Tests.** `p15_alias_fallback` failover tests across `/v1/chat/completions` (non-stream
provider error + streaming connect error + price flip), `/v1/responses` (non-stream
timeout + streaming pre-commit error event, including chain-exhausted 502), `/v1/messages`
(non-stream provider error + streaming pre-commit error event); `p2_post_commit_error`
remains the post-commit no-failover case.

---

## D189 — Admin Aliases page clarifies fallback semantics and refreshes canonical targets

*2026-12-25*

**Decision.** `ui/src/pages/Aliases.tsx` adds a short help block explaining routing
(single resolution before planning), shadowing a real model (rows renamed, both providers
join one price-sorted fallback chain, pre-commit failover) and new-name aliases (target
validation and immediate restore on delete). Refresh reloads both aliases and canonical
models; saving or removing an alias reloads both (shadowing changes the canonical list);
opening the editor refreshes canonical models and surfaces a model-load error in the
dialog; PageHeader/dialog descriptions are user-facing instead of raw HTTP text. `ui/dist`
is rebuilt and committed with the source (D131).

**Why.** The page could leave stale canonical model choices after a shadowing alias edit
and did not tell operators that aliases merge fallback chains.

**Refs.** D72, D131, D187; `ui/src/pages/Aliases.tsx`; `ui/dist`.

**Tests.** `cd ui && npm ci && npm run build && npm run typecheck`; `p7_admin_ui` embedded
dist checks; alias API behaviour covered by `p15_alias_fallback`.

---

## D193 — README slimming, user-docs consolidation and bundled-skills refresh (budget held at 40 KiB)

*2026-12-25*

**Context.** The README had grown to 320 lines with large tables (asset tables, a media
table, curl examples, architecture tables) and did not load comfortably on a phone. The
user-facing "how do I / how does it work / what are the risks" material was spread
between the README and the bundled skills, and the skills still described the pre-fix
behaviour (no service mode, no port fallback, no connect, old sync triggers, old alias
wording). The D153 byte budget for the four embedded router skills is 40 KiB.

**Decision.**
- `README.md` is a landing page (about 100 lines / 6 KB): one-paragraph pitch, install
  one-liner, 60-second quickstart (service status/logs → admin UI Connect page → agent
  data/MCP URLs and the `atomic-router-local` key rule → provider key + auto-sync),
  compact eight-plugin one-line list, four bundled skill URIs, doc pointers, contributing
  and license. No wide tables.
- User-side detail moves to `docs/usage.md` (listeners/URLs, connect and client key
  rule, standardized surfaces and request examples, aliases/fallback/failover, MCP tools
  and media, fal entries and `/v1/images/generations`, plugins/keys, admin UI and 20 admin
  ops, records/costs/budgets, architecture at a glance, caveats and risks) and
  `docs/plugins.md` (eight shipped plugins, install/update/remove, settings/sync states,
  dynamic catalogs and triggers, dependencies/combo plugins, writing a plugin, caveats).
  `docs/self-hosting.md` gains service mode, ports/fallback/readiness/overrides, connect,
  logs and uninstall; `docs/keys-needed.md` gets the auto-sync note and rounded catalog
  counts; `llms.txt` is a short four-skills + docs/spec index.
- Bundled skills are updated to D180–D192 behaviour: `atomic-router` (install progress +
  service auto-start, service commands/log path, busy-port fallback/readiness line/
  CLI overrides/`--help`, `connect` CLI + Connect page + client key rule, provider key
  setting and auto-sync/`missing_settings`, alias chain merge/shadowing, 20 admin ops
  incl. `admin_connect_info`, costs/records), `atomic-router-plugins` (keyless no-op
  stays due, `missing_settings`, setting change wakes the loop, Sync now, counts),
  `atomic-router-security` (client key/data_tokens rule, 20 admin tools, service logs),
  `add-a-plugin` (sync triggers and `Plugin` fields; contract unchanged by D180–D192).
- The four skills total 40,281 bytes — inside the existing 40 KiB (40,960 B) budget, so
  the cap and its test stay unchanged (no 48 KiB bump needed).

**Why.** A phone-friendly README with the docs/skills carrying depth keeps the front page
loadable while every user-side "how / what / caveats / risks" question still has one
canonical place.

**Refs.** D153, D180–D192; `README.md`; `docs/usage.md`; `docs/plugins.md`;
`docs/self-hosting.md`; `docs/keys-needed.md`; `llms.txt`; `skills/*/SKILL.md`;
`crates/mcp/src/skills.rs` (`bundled_skills_are_embedded_under_router`).

**Tests.** `cargo test -p atomic-router-mcp --lib` (skills count/URI/size); markdown link
check of README/docs/llms.txt; `wc -l -c README.md` (103 lines / 6,338 B).

---

## D194 — v0.2.0 release prep: workspace version 0.2.0 and `[plugins] default` ids at v0.2.0

*2026-12-25*

**Decision.** Bump the workspace package version to `0.2.0`
(`Cargo.toml`, with `Cargo.lock` updated by cargo) and point the eight `[plugins]
default` GitHub ids at the `v0.2.0` tag in `config/default.toml` and the embedded
`PluginsConfig::default()` in `crates/config/src/schema.rs`; the config test
`default_plugin_list_is_the_eight_shipped_github_ids` and the spec default-config block
(`spec/data-shapes.md` §2) move to `v0.2.0`. `ui/package.json` and
`ui/package-lock.json` move to `0.2.0` too (`ui/dist` is unchanged by the version). The `p13_distribution` fake binary fixture
prints `atomic-router 0.2.0` to match. `install.sh` is unchanged (it installs the latest
release or `ATOMIC_ROUTER_VERSION`); README install examples stay tagless. Release
preconditions: tag `v0.2.0` and let the release workflow publish the 8 wasms, 3 binaries,
`install.sh` and `SHA256SUMS`; a first boot on an older config keeps its own
`[plugins] default` ids, and a fresh install resolves the `v0.2.0` ids once the tag
exists.

**Why.** The fix streams D180–D192 change default behaviour (port fallback, service,
connect, sync states, alias chain merge, pre-failover stream errors), so the shipped
binary and the plugin ids users install by default move to the `v0.2.0` release together.

**Refs.** D152, D158, D179; `Cargo.toml`; `Cargo.lock`; `config/default.toml`;
`crates/config/src/schema.rs`; `crates/atomic-router/tests/p13_distribution.rs`;
`spec/data-shapes.md` §2.

**Tests.** `cargo test -p atomic-router-config --lib`;
`cargo test -p atomic-router --test p13_distribution`; the AGENTS.md verification
sequence (fmt, clippy, check, wasm builds, workspace tests, conformance) and
`cd ui && npm ci && npm run typecheck`.

---

## D195 — Docs and spec brought to D180–D192 truth; ADR bounds to D1–D195

*2026-12-25*

**Decision.** Update the living docs/spec where D180–D192 changed truth (old ADRs stay
untouched): `docs/architecture.md` (bind fallback/readiness/CLI overrides, service mode,
`connect`, sync triggers and `missing_settings`/counts, `admin_connect_info`/Connect page,
CLI scope, clap flags, ADR bound D1–D195, ledger Q1–Q87), `docs/vision.md` (port
fallback/service/connect, alias chain merge, bound D1–D195), `spec/data-shapes.md`
(bound D79–D195, default ids `v0.2.0`), `spec/implementation-plan.md` (stream D187–D195
history), `spec/L1-containers.md` (busy-port fallback, CLI-only process management, logs
dir, client key sample), `spec/L2-components.md` (alias chain merge, settings wake,
connect info, sync fields), `spec/L3-flows/mcp-admin.md` (20 admin ops), `spec/L3-flows/
provider-load.md` (keyless no-op, setting-change wake), `spec/security.md` (sample key,
service log location), and `spec/open-questions.md` (state 2026-12-25: no new gaps, skill
budget held). Headers carry the latest ADR (`D1–D195` / `D79–D195`).

**Why.** The fixes changed observable behaviour and the op count; leaving the headers at
`D1–D178`/`D79–D192` or the flow lists at 19 ops would make the spec lie.

**Refs.** D51, D180–D192; `docs/architecture.md`; `docs/vision.md`; `spec/*.md`.

**Tests.** `grep` for stale `19 admin`, `v0.1.0` default ids and `D1–D178`/`D79–D192`
headers; full AGENTS.md verification sequence.

---

## D209 — Connect page: copy-pasteable Freehand commands, MCP = admin warning, required-mode placeholder

*2026-12-25*

**Decision.** The Connect page (`ui/src/pages/Connect.tsx`) renders the Freehand
integration as real commands built from `admin_connect_info`'s `snippets.freehand`
fields: `export ATOMIC_ROUTER_API_KEY=<key>`,
`freehand --provider openai-chat --api-base <data>/v1 --api-key-env ATOMIC_ROUTER_API_KEY
--model <chat model> -p "Say hi"` (the model is the first declared `chat` model from
`admin_models_list`, else `<chat model>`) and
`freehand mcp add atomic-router --url <mcp> --header "Authorization=Bearer <key>"`,
plus a `~/.freehand/config.json` snippet (`connections.atomic-router` with `provider:
"openai-chat"`, `api_base`, `auth: "api_key"`, `api_key_env`, `model`; top-level
`active_connection`/`provider`/`api_base`/`api_key_env`/`model`; `mcp_servers.atomic-router`
with the URL and `Authorization` header) — all flags verified against Freehand's CLI
(`--provider openai-chat --api-base --api-key-env --model`; `mcp add NAME --url URL
--header NAME=VALUE`). A prominent warning card states that the MCP endpoint exposes all
20 `admin_*` tools without the admin token (settings writes, plugin install/remove,
prices, aliases, records), in both any-key and `data_tokens` modes, linking the
`atomic-router-security` skill. In `client_key.mode = "required"` the UI renders
`<your data_token>` and the configured token count everywhere the sample key appeared
(including rewriting the backend snippet strings that carry
`client_key.sample = atomic-router-local`), instead of a misleading sample; the backend
`admin_connect_info` shape is unchanged here (Fix F owns it, the UI already honours new
`mode`/`sample` values).

**Why.** Tryout evidence (freehand-user 4.1/9, security-skeptic B6/§2.2, job-seeker #2):
the Freehand snippet was three `key: value` lines no CLI accepts, the MCP=admin blast
radius was invisible on Connect, and required mode printed a sample key that 401s.

**Refs.** D190–D192; `ui/src/pages/Connect.tsx`; `crates/atomic-router/tests/p7_admin_ui.rs`.

**Tests.** `cargo test -p atomic-router --test p7_admin_ui` (bundle strings);
`cd ui && npm ci && npm run build && npm run typecheck`; full AGENTS.md sequence.

---

## D210 — Admin UI clarity: plugin help map, records entry name, first-run checklist, login token prominence

*2026-12-25*

**Decision.** The admin UI carries a static help map of the eight shipped plugins
(`ui/src/lib/pluginHelp.ts`: display name, one-line purpose, price/free limits, where to
get the key with signup URL where known, what leaves the machine, matched on
`provider_<token>` in `plugin_key`/`slug`). Plugins and Settings use the display name +
purpose as the primary label with the wasm slug as secondary; the plugin detail page adds
a help card (purpose, price/free limits, key source link, data flow, how to set the key);
Settings adds a “How to set a key” helper, per-row key/signup link and a non-empty empty
state linking Plugins. The Records list shows `entry ?? model` (and both when present)
under “Model / entry”, reading the optional `entry` field added to record rows; record
detail is unchanged. Overview’s Get-started card is a three-step checklist (1 start /
connect, 2 set a provider key, 3 try a tool/model) with completion ticks and a mention of
`atomic-router connect`; Login shows the `cat ~/.atomic-router/admin.token` command in a
prominent callout above the token field and mentions `atomic-router connect` for custom
managed dirs.

**Why.** Tryout evidence (job-seeker #4/#21/#53–#56, confused-newbie #1/#4/#8, freehand-user
#24): raw wasm slugs with no purpose/cost/signup, `mcp_tool` record rows all
`model: null`, a non-technical first-run path missing, and the token path hidden below
the fold.

**Refs.** D131, D132, D191; `ui/src/lib/pluginHelp.ts`; `ui/src/components/PluginHelpCard.tsx`;
`ui/src/pages/{Plugins,PluginDetail,Settings,Records,Overview,Login}.tsx`;
`ui/src/lib/types.ts`; `crates/atomic-router/tests/p7_admin_ui.rs`.

**Tests.** `cargo test -p atomic-router --test p7_admin_ui` (bundle strings);
`cd ui && npm ci && npm run build && npm run typecheck`; full AGENTS.md sequence.

---

## D206 — `jobs_match` scores the same job text from objects or `job_ids`; estimate `limit: 0` returns the total match count

*2026-12-25*

**Decision.** `jobs_find_companies` `open_role` objects now carry compact job text:
`description` (the upstream `description`, falling back to `description_markdown` then
`description_raw`, truncated to the same 6,000 chars `jobs_match` uses) and
`requirements` (the same `requirements` / `requirements_summary` / up to 4 `skills`
extraction `jobs_match` uses). `jobs_match` uses a `jobs` object as-is when it has both a
non-empty description and a requirements-bearing field; an object lacking job text is
refetched with `hirebase_get_job` (`return_markdown_description: true`, $0.005 per job)
and the refetch is listed in `costs` (total + note) and `refetched_job_ids`. An object
with neither job text nor a job id is a 400 `invalid_request`. `normalized_job` prefers
`description` over `description_markdown`/`description_raw` so a search role object and a
`hirebase_get_job` record of the same job produce identical decision `state.jobs`,
questions and scores. `jobs_find_companies` allows `limit: 0` only when `estimate:true`
(`limit` 1–25 otherwise): `jobs_find_companies` passes `limit: 0` to the free
`hirebase_estimate` and returns the total in `total_matches` (also in
`estimate.matching_jobs`); with `limit` 1–25 `total_matches` is the estimate's
`matching_jobs` when Hirebase knows it and `null` when capped at the limit. Tool
descriptions and `skills/jobs/SKILL.md` document the positions and costs.

**Why.** The tryout passed a search-result role object to `jobs_match` and got a
materially different (flattering) score and no must-haves because the role object had no
description; `limit: 0` was rejected by `jobs_find_companies` although the note and
Hirebase skill promised it for the total match count.

**Refs.** D151, D171; `crates/provider-jobs/src/tools.rs`; `skills/jobs/SKILL.md`.

**Tests.** `cargo test -p atomic-router-provider-jobs --lib`: the same job fixture scored
through `jobs_find_companies` role objects and through `job_ids` yields identical decision
state, questions, scores and must-haves; a text-less object refetches with cost/note and
`refetched_job_ids`; text-less/no-id errors; estimate `limit: 0` returns `total_matches`
and non-estimate zero is rejected.

---

## D207 — Jobs profile validation, optional links, Free-plan ingest fallback, send-resume safety, private `/data` files

*2026-12-25*

**Decision.** Four tightenings in `crates/provider-jobs`:

- **Profile validation.** `jobs_profile set` validates `preferences.seniority`
  (`Entry`/`Junior`/`Mid`/`Senior`/`Executive`), `preferences.work_arrangement`
  (`Remote`/`Hybrid`/`In-Person`) and `preferences.salary_floor` (finite number >= 0,
  never a string); bad values are 400 `invalid_request`. Enum input is
  case-insensitive and stored canonicalized. `links` is optional: `[]`, `null`, `""` or
  `"none"` are accepted, normalized to `[]`, and `links` is removed from the fixed
  missing list (14 required fields; `next_question` no longer asks for links).
- **Resume ingest on a Free plan.** `jobs_profile ingest` keeps the consent gate and
  still calls `hirebase_embed_resume` first. On a dependency error (including 429
  `limit_exceeded` / `insufficient_balance` for 0 included embeds) a **text** resume is
  parsed locally into profile-shaped suggestions (name, email, phone, links, summary,
  skills; `profile::suggestions_from_text`), saved as suggestions and returned as a
  normal result `{parsed, applied:false, parsed_locally:true, uploaded:false, note,
  embed_error, costs}`; a **file** resume returns an `is_error:true` `embed_failed` result
  with the plan/meter explanation (`m_resume_embeds`, Free plan includes 0 resume embeds),
  the full top-up URL `https://api.hirebase.org/v2/billing/portal` and the
  `jobs_profile set` alternative. `jobs_create_resume save embed:true` still saves the
  resume and returns `{saved:true, embedded:false, embed_error, note}` instead of
  propagating the quota error.
- **`jobs_send_resume` safety.** Recipients (`to` entries and `reply_to`) are validated
  as `local@domain.tld` before the preview (400 `invalid_request`; `test-agent@atomicmail`
  is rejected). The preview is a normal result (`is_error:false`):
  `{sent:false, needs_confirmation:true, preview:{...}, warnings:[], message}`; a preview
  without an attachment has `preview.attachment:null` and a `no attachment` warning. The
  duplicate guard (is_error:true, `resend:true` bypass) and the `confirm:true` send are
  unchanged.
- **Private PII files.** New `fsutil` writes every jobs-crate `/data` file
  (`profile.json`, `profile_suggestions.json`, `resume.md`, `resumes/<job_id>.md`,
  `resume_embedding.json`, `applications.jsonl`, `contacts_tasks.json`) atomically with
  mode 0600 inside directories narrowed to 0700 on unix; on wasm32-wasip2 (`cfg(unix)` is
  false) the host process umask (`0o077`, Fix E) governs created files.

**Why.** The job-seeker tryout stored `seniority:"Entry-level"` and
`salary_floor:"sixty five thousand"` verbatim, could never mark a profile complete without
inventing a link, dead-ended on the Free plan's 0 resume embeds with a generic
`limit_exceeded`, saw a normal preview rendered as an error and could send to a malformed
address or with no attachment, and left world-readable PII files behind.

**Refs.** D151, D171; `crates/provider-jobs/src/{fsutil,profile,tools}.rs`;
`skills/jobs/SKILL.md`.

**Tests.** `cargo test -p atomic-router-provider-jobs --lib`: profile enum/salary
validation and canonicalization, links none/empty completion (14 missing fields), local
text parser, ingest quota fallback (text ok + file error + actionable strings), resume
save embed quota, email/reply_to validation, no-attachment preview warning, non-error
preview, and 0600 files inside 0700 dirs on unix.

---

## D208 — Atomic Mail skill matches verbatim JMAP responses; `Record.entry` names the `mcp_tool` in records

*2026-12-25*

**Decision.** `skills/atomic-mail/SKILL.md` states that the plugin forwards the hosted
Atomic Mail MCP response content verbatim and that several read/search tools answer raw
JMAP-shaped JSON (`{"methodResponses":[["Email/query", {...}, "c0"], ...]}`) rather than a
flat object; the tool bullets were adjusted to describe where the fields live instead of
promising flattened shapes. The provider code is unchanged (no shape rewriting) and its
skill test now asserts the drift note. `admin_records_list` and `admin_records_get`
add `Record.entry`: for `kind = "mcp_tool"` rows it is the first non-null attempt `entry`
(the plugin-local tool name, e.g. `jobs_send_resume`), and `null` for every other kind or
when no attempt has an entry; `spec/data-shapes.md` documents `Record.entry`. CSV columns
are unchanged.

**Why.** The tryout saw raw JMAP `methodResponses` from mail tools despite the skill's
friendly shapes, and records list rows for `mcp_tool` had no tool name (`model:null`,
entry only in record detail).

**Refs.** D149, D151, D105, D141; `skills/atomic-mail/SKILL.md`;
`crates/provider-atomic-mail/src/lib.rs`; `crates/control/src/records.rs`;
`spec/data-shapes.md`; `crates/atomic-router/tests/p4_mcp_admin.rs`.

**Tests.** `cargo test -p atomic-router-provider-atomic-mail --lib` (skill mentions
verbatim outputs and `methodResponses`); `cargo test -p atomic-router --test p4_mcp_admin`
(records list/get expose `entry` for `mcp_tool` rows and `null` for chat/embedding rows).

## D200 — Alias keys allow `/`; alias-target and unknown-model errors name the fix

*2026-12-25*

**Context.** Tryout finding B1/B6–B8: canonical model names almost all contain `/`
(`openai/gpt-4o-mini`, `mistralai/mistral-nemo`), so shadowing a real model with an alias
— the core alias/fallback scenario — was impossible: alias validation rejected `/`. A
target that happened to be an alias key reported `unknown canonical model`, and an unknown
model error gave no pointer to `/v1/models` or `search_tool`.

**Decision.**
- `valid_alias` accepts `[A-Za-z0-9._:/-]{1,100}` (whitespace/control still rejected); the
  REST path accepts the URL-encoded `%2F` form (`PUT`/`DELETE /api/v1/admin/aliases/{alias}`),
  which axum matches and the admin extractor percent-decodes; MCP args are plain strings.
  The admin UI already encodes alias names with `encodeURIComponent`.
- `aliases_set` checks whether the target is itself an alias key before the canonical-model
  lookup and returns `invalid_request` `details.field = "target"`, message `target "…" is
  itself an alias key; point the alias at a canonical model`.
- `routing::plan`'s `unknown_model` message points at `/v1/models` or `search_tool`; the
  `details {model, surface}` shape is unchanged.
- Chain merge/shadow/removal is verified end-to-end for `openai/gpt-4o-mini →
  mistralai/mistral-nemo` across two provider copies (row rename in the same transaction,
  contract-chain failover, removal restores the canonical row).

**Why.** The documented shadowing/fallback feature must work for every catalogue chat
model name; error messages should say what to do next.

**Refs.** D72, D136, D187; `crates/control/src/aliases.rs`, `crates/routing/src/lib.rs`;
`crates/atomic-router/tests/p15_alias_fallback.rs`.

**Tests.** `p15_alias_with_slash_shadows_canonical_model_and_merges_chain`,
`p8_alias_charset_validation`.

## D201 — Provider-qualified media/tool names, priced-first ambiguity and resolvable examples

*2026-12-25*

**Context.** Tryout findings: `/v1/images/generations` example `image_generate` is
ambiguous on the default install (aimlapi + fal both declare it) and the error advised
`pass the registered mcp_name` while suggesting the same ambiguous bare name; "did you
mean" ranked an unpriced dynamic entry above the curated/priced one; MCP and images used
the same resolver.

**Decision.**
- `catalog::resolve_tool` order: exact registered `mcp_name` → normalized `mcp_name` →
  provider-qualified `<short>:<local_name>` (or `<plugin_key>:<local_name>`) → declared
  plugin-local name when unique → `Ambiguous { candidates, example }` → `NotFound`.
  The provider short name comes from a new `shared::naming::short_plugin_name`: `local:<stem>`
  → `<stem>`, GitHub asset stem without `.wasm` and without a leading
  `atomic_router_provider_` (e.g. `fal`), so `fal:image_generate` resolves unambiguously.
- Ambiguous candidates and `did you mean` suggestions are ranked priced/curated first
  (`sort_price` below the unknown sentinel, cheapest first, then `mcp_name`); equal edit
  distance prefers priced entries.
- Ambiguous errors list the sorted candidates and a resolvable example (provider-qualified
  when the short name is unique, else the registered `mcp_name`); MCP error data carries
  `{candidates, example}`.
- `Catalog::media_example` returns the cheapest priced media entry's resolvable qualified
  name; the images missing-model, unknown-model and not-a-media messages use it (fallback
  `image_generate` only when no media entry is registered).

**Why.** A default install must have a documented example that actually resolves, and
ambiguity errors must not be circular.

**Refs.** D137, D143; `crates/shared/src/naming.rs`, `crates/catalog/src/lib.rs`,
`crates/ingress/src/images.rs`, `crates/mcp/src/server.rs`.

**Tests.** `p18_media_qualified_names_and_ambiguous_errors`, `p10_wire_media`.

## D202 — `/v1/models?surface=` filter

*2026-12-25*

**Context.** `/v1/models` listed all 459 standardized-surface models with no surface
filter; Freehand's model picker showed `audio_stt` models first, which 404 on chat.
`?surface=chat` was ignored.

**Decision.** `GET /v1/models` accepts `?surface=chat|realtime|decision|audio_tts|audio_stt|embedding`,
repeatable and comma-separated (`?surface=chat,embedding`, `?surface=chat&surface=embedding`).
A canonical name is kept when at least one of its model rows is on a requested surface
(deduplicated, `id` ascending); `?include=pricing,aliases` combine unchanged, and the
Anthropic shape honors the filter. An unknown surface value → 400 `invalid_request`
(message names the six valid values; data-plane envelopes carry no `details`); an empty
value is ignored.

**Why.** OpenAI-compatible clients need a usable chat-model list without inspecting
`pricing.surface`.

**Refs.** D141, D142; `crates/ingress/src/models.rs`.

**Tests.** `p18_models_surface_filter`, unit `models::tests::surface_filter_parsing`.

## D203 — `rate_limited` + `Retry-After`, provider attribution, model-before-budget, admin/connect fixes

*2026-12-25*

**Context.** Tryout findings: rate-limit 429 reused `overloaded` and sent no `Retry-After`;
an upstream 401 was passed through with no provider named; over-budget requests returned
429 before model validation; `missing required setting` gave no remediation; admin POSTs
required `Content-Type` even with no body; plugin settings routes required the full
versioned URL-encoded id and 404 listed no candidates; connect snippets in required
`data_tokens` mode showed the any-key sample.

**Decision.**
- Add `ErrorKind::RateLimited` (closed set 21 kinds, code/type `rate_limited`, HTTP 429);
  the data-plane rate limit returns it with `details {limit: "rate_limit_rpm"}` and a
  `Retry-After` header in whole seconds until the next fixed window.
- Pass-through `provider_error`s carry `details {provider: plugin_id}` (from
  `classify_host_error`, pre-commit stream `ProviderEvent`, the images opaque-error path and
  the MCP `host_error`); data-plane error responses also set
  `X-Atomic-Router-Provider: <plugin_id>`. Body envelopes stay unchanged.
- The spend-cap check validates `model` first (chat/embeddings/audio/decisions plan, images
  resolve, realtime query, multipart `model` for transcription): an unknown/malformed model
  returns its 404/400 even over budget; a valid model still gets 429 `budget_exceeded` and
  the error record.
- `missing required setting …` messages add `; set it in the admin UI (Plugins) or call
  admin_settings_set (REST: PUT /api/v1/admin/settings/<plugin_id>/<name>)` (chat surfaces
  and MCP tool errors).
- Admin extraction reads the body first; `Content-Type: application/json` is required only
  when a POST/PUT/DELETE body is non-empty (empty bodies need no header).
- `admin_plugins_get`, `admin_settings_list?plugin_id=` and `admin_settings_set` resolve a
  plugin short reference — id/key, unique slug, unique short provider name or asset stem
  (`fal`, `atomic_router_provider_fal`). Unknown → 404 `not_found` with
  `details.candidates`; ambiguous → 409 `conflict` with `details.candidates`.
- In required `data_tokens` mode `admin_connect_info` returns
  `client_key.sample = "<your data_token>"`, uses the placeholder in every snippet and
  states the configured token count in the note; any-key mode keeps `atomic-router-local`.

**Why.** Each item was a real-user blocker in the v0.2.0 tryouts; error discriminators and
remediation text must match what clients act on.

**Refs.** D69, D81, D114, D141, D190; `crates/shared/src/error.rs`,
`crates/ingress/src/{routes.rs,attempts.rs,security.rs,errors.rs,tool_loop.rs,images.rs}`,
`crates/control/src/{router.rs,plugins.rs,settings.rs,connect.rs}`, `crates/mcp/src/tools.rs`.

**Tests.** `p8_data_plane_rate_limit`, `p18_upstream_attribution_and_missing_setting_hint`,
`p18_budget_validates_model_before_budget`,
`p18_admin_plugin_short_refs_and_empty_body_content_type`, `p16_connect`,
`p4_admin_rest_validation`.

## D204 — MCP `GET /mcp` 405, `tools/list` order, protocol negotiation, `search_tool` OR/prefix ranking

*2026-12-25*

**Context.** Tryout findings: `GET /mcp` 405 carried a bare `method not found`; `/mcp/`
was 404; `search_tool` was the last of ~1,042 tools (page 11); `initialize` answered
`2025-11-25` to a `2026-07-28` offer without documentation; natural queries returned
`[]` and ranking hid priced curated entries behind unpriced dynamic ones.

**Decision.**
- `GET /mcp` and `GET /mcp/` return 405 with `Allow: POST` and a human JSON-RPC `-32601`
  message (stateless Streamable HTTP: POST only); `/mcp/` is routed as the same endpoint
  for POST. Other unknown paths keep the 404 `-32601` fallback.
- `tools/list` order is `search_tool`, then the 20 admin tools sorted by name, then catalog
  entries sorted by `mcp_name`; pagination preserves that order with the cursor being the
  last tool name of the page (an unknown cursor yields an empty page).
- Protocol negotiation follows rmcp 3.17/SEP-2567: `initialize` echoes `2025-11-25` when
  offered and answers `2025-11-25` when offered `2026-07-28` (that revision has no
  `initialize` handshake); `MCP-Protocol-Version: 2026-07-28` headers/`_meta` are the
  normal stateless path. Documented in `data-shapes.md` §7.
- `search_entries_fts` splits the query into word tokens, drops stopwords and 1-character
  tokens (falling back to raw tokens when all were stopwords), and builds an FTS5 OR of
  prefix phrases (`"imag"* OR "cat"*`). Ranking: known-price entries (`sort_price` below
  the sentinel) first, then `bm25` ascending, then `sort_price`, then `mcp_name`. A
  zero-result `search_tool` response adds a short `hint`; limit/fields are unchanged.
  A shared `shared::text::STOPWORDS` table serves search and merge matching.

**Why.** Agents must find `search_tool` on page 1, natural queries must return tools, and
curated known-price entries must rank ahead of unpriced dynamic ones.

**Refs.** D70, D104, D105, D120, D137; `crates/mcp/src/{lib.rs,tools.rs,server.rs}`,
`crates/store/src/catalog.rs`, `crates/catalog/src/search.rs`, `crates/shared/src/text.rs`.

**Tests.** `p18_mcp_get_405_order_and_protocol_negotiation`,
`p18_search_tool_natural_query_ranking_and_hint`, `p4_search_tool_fts`,
`tools::tests::p4_mcp_pagination_order`.

## D205 — Tool merge: stopword/whole-word matching, default `merge_max` 32, merged-count header

*2026-12-25*

**Context.** Tryout finding 3.3: the default `[tools] merge = "matching"` merged 64
entries (~10.8k estimated input tokens) into an ordinary Freehand request because request
words such as `with`, `from`, `exactly` matched catalog tags; the only visibility was the
admin `prompt_breakdown`.

**Decision.**
- `tool_matches_request` compares whole words only: request words must be 3+ characters
  and not English stopwords (`shared::text::is_stopword`); keywords are whole tag or
  local-name words of 2+ characters that are not stopwords; the simple plural `s` still
  matches. `matching` therefore merges ~2 entries for `"echo image"` and 0 for
  `"Reply with exactly: hello from router"` / `"Say hi in three words"` against the test
  catalogue, instead of hitting the cap on stopwords.
- Default `[tools] merge_max` drops 64 → 32 (config default, `config/default.toml`, config
  tests); explicit `merge_max` validation stays `0..=1024`. Client-declared tools still
  merge (same rule) and shadow same-name entries; the added JSON stays small because only
  real matches merge.
- Chat responses (stream and complete) carry `X-Atomic-Router-Merged-Tools: <n>` with
  the number of catalog entries added; `prompt_breakdown.merged_tools` remains the token
  estimate.

**Why.** A default-on merge must not silently add thousands of tokens to ordinary agent
prompts, and clients need a cheap signal of how much was added.

**Refs.** D88, D140, D142, D147; `crates/translation/src/tools.rs`,
`crates/ingress/src/tool_loop.rs`, `crates/config/src/schema.rs`, `config/default.toml`.

**Tests.** `p18_tool_merge_header_and_ordinary_prompt_cost`,
`p9_tools_merge_matching_filters_by_request_words`, `p11_merge_default_matching_and_merge_max_cap`,
`translation::tools::tests::matching_ignores_stopwords_and_short_words`,
`config::schema::tests::tools_merge_defaults_and_values`.

---

## D196 — Runtime address file `<managed_dir>/run.json`; `connect` and `service status` read it

*2026-12-25*

**Decision.** At boot, after the listeners are bound and boot work finishes and before the
readiness line, the router writes `<managed_dir>/run.json` (mode 0600, atomic temp+rename)
with `{pid, started_at, data: "host:port", mcp, admin, version}` carrying the ACTUAL bound
addresses; the file is removed on clean shutdown (SIGINT/SIGTERM graceful stop) and by a
drop guard on an early serve/boot error. A record is *live* only when its pid is alive and
its recorded admin listener answers `GET /healthz` (500 ms probe). `atomic-router connect`
reads it first: live → fetches `GET /api/v1/admin/connect` from the recorded admin address
(or renders the recorded addresses without catalog counts if that endpoint does not
answer); `--data-addr`/`--mcp-addr`/`--admin-addr` given to `connect` are validated like
`[listen]`, applied to the configured fallback and tried as admin candidates. Only when
`run.json` is absent, stale or unreadable does `connect` fall back to the configured (or
overridden) addresses, with a note naming `run.json`, the `listening data=… mcp=… admin=…`
readiness line / service log and the admin UI Connect page — never the false "not
answering on the configured admin listener" note for a live router. `service status`
reports `running: yes` from the same live check (not label presence), prints the live
addresses when running, and reports a loaded-but-unanswering service as `running: no` with
the last log lines.

**Why.** With port-0/busy-port fallback and `--*-addr` overrides, the configured addresses
are not the bound ones; all six v0.2.0 tryout reports hit `connect` printing the wrong URLs
(and a misleading note) while the router was live on other ports. `run.json` is the single
runtime source of truth for the CLI and service status; the admin `/connect` endpoint
already had the truth for HTTP/admin-UI clients, and `connect` now reads it through the
recorded address.

**Cost.** One extra state file in the managed directory (addresses only, no secrets, 0600)
and a pid + loopback probe on `connect`/`status`; a killed process (`SIGKILL`) leaves a
stale `run.json` that is detected by the pid and `/healthz` checks rather than removed.

**Refs.** D180, D182, D190, D192; `crates/atomic-router/src/runinfo.rs`,
`crates/atomic-router/src/lib.rs` (`connect`, `serve`), `crates/atomic-router/src/service.rs`;
`spec/data-shapes.md` §2 "Runtime address file and discovery".

**Tests.** `p17_run_json_live_addresses_connect_and_clean_shutdown`,
`p17_connect_reports_busy_port_fallback_and_listen_overrides`,
`p16_connect_cli_summary_live_and_fallback`.

---

## D197 — Service mode hardening: per-config launchd label, install-time HOME, idempotent install, verified status, honest installer

*2026-12-25*

**Decision.** (1) The launchd label is unique per canonical config path:
`com.aimlapi.atomic-router.<8 hex of SHA-256(canonical config path)>`; the plist is
`~/Library/LaunchAgents/<label>.plist`, so parallel/temp-HOME installs coexist. (2) The
launchd plist sets `EnvironmentVariables` `HOME=<install-time HOME>` and
`PATH=/usr/bin:/bin:/usr/sbin:/sbin`, and `Umask` 63 (0077); the systemd user unit keeps
`atomic-router.service` but sets `Environment` HOME/PATH and `UMask=0077`. (3) macOS
install is idempotent and race-free: write the plist → bootout an existing job and poll
`launchctl print` until gone → bootstrap (fallback `load -w`, one unload/retry if already
loaded) → enable → `kickstart -k` with backoff retries (100/250/500/1000/2000 ms) and a
loaded check; failures return nonzero with a clear message, restore the previous plist and
re-bootstrap/kickstart a previously loaded job (a fresh failure removes the plist); it
also migrates a pre-D197 fixed-label job (`com.aimlapi.atomic-router` in this HOME:
bootout, remove its plist, restore on failure), `status` warns while a legacy job is
loaded and `uninstall` removes it; `start`/`stop`/`restart` are idempotent. (4) `status` reports installed/loaded from the
unit + service manager and `running` from `run.json` + `/healthz`, warns when the loaded
launchd job's plist path is not this install's unit, and for a loaded-but-unanswering
(crash-looping) service reports `running: no` with a note and the last log lines. (5)
`install.sh` waits (`ATOMIC_ROUTER_START_TIMEOUT`, default 30 s) for `run.json` after a
successful `service install`, prints the ACTUAL bound URLs with a loud WARNING per
configured port that fell back, the admin token path and the client-key line ("Client key:
any value, e.g. atomic-router-local — see `atomic-router connect`"); when running, its
`Next steps` omits the stale "Start the router" line; a failed `service install` or a
service that never answers exits nonzero (1) and says the router is not running.

**Why.** Tryouts exposed a fixed per-user label owned by another temp HOME's install,
launchd dropping the install-time `HOME` (config/logs in the temp HOME, admin token/DB in
the real one), `service install` over a running service booting it out and failing
(kickstart 113) while leaving it down, `status` reporting `running: yes` from label
presence or for a crash-looping config error, `install.sh` exiting 0 on service failure
and printing configured URLs/"Start the router" after starting the service.

**Cost.** Labels are no longer a single fixed string (docs/scripts naming the plist must
read `service status`); launchd builds a hash of the canonical config path; install and
restart can take a few seconds of retry backoff on a real launchd race; Linux keeps one
unit name per user and relies on `run.json` + `/healthz` for `running`.

**Refs.** D182, D183, D196; `crates/atomic-router/src/service.rs`,
`crates/atomic-router/src/main.rs`, `install.sh`; `spec/data-shapes.md` §2 "Service mode".

**Tests.** `p14_launch_agent_plist_contents`, `p14_systemd_unit_contents`,
`p14_macos_service_install_status_uninstall_with_launchctl_shim`,
`p14_linux_service_install_status_uninstall_with_systemctl_shim`,
`p17_service_status_uses_run_json_warns_foreign_job_and_shows_crash_loop_log`,
`p17_macos_install_failure_restores_previous_service_and_returns_nonzero`,
`p13_install_reports_progress_steps_and_installs_service`,
`p13_install_service_fallback_warns_and_prints_bound_urls`,
`p13_install_service_failure_prints_manual_command_and_exits_nonzero`,
`p13_install_service_not_ready_exits_nonzero_and_says_not_running`,
`p17_macos_install_migrates_and_restores_legacy_label`.

---

## D198 — Backup restore self-heal, effective plugin status in list/get, documented backup set

*2026-12-25*

**Decision.** (1) Boot self-heal: for every active plugin whose
`plugins/<slug>/module.wasm` is missing (e.g. a database restored without `plugins/`) the
router re-fetches the wasm from its recorded source id (`plugins.source_ref`/`id`, with
the same GitHub token and `ATOMIC_ROUTER_GITHUB_BASE_URL` rules as install) and
reinstalls it keeping settings and operator prices; a failed fetch/reinstall marks the
plugin `status = "error"` with `status_error` and logs a WARN, and boot continues. (2)
`admin_plugins_list` and `admin_plugins_get` share an effective status: an active row
whose `module.wasm` is missing on disk is reported `error` with the read error as
`status_error` (never `active` for an undescribable plugin); `admin_plugins_refresh` on a
missing/unreadable module marks the plugin error and returns the `Plugin` (200) instead of
a 500. (3) The backup set is `router.sqlite3` (SQLite `.backup` while running, or
stop-and-copy), `admin.token`, `config.toml` and `plugins/` (every `module.wasm` and
`data/`), restored while the router is stopped; a database-only restore is healed by (1)
when the network/recorded sources are available.

**Why.** A documented DB-only restore left all eight plugins with missing modules but
listed `active`, boot only logged a describe WARN, the list and single GET disagreed, and
refreshing returned 500; restored catalogs looked healthy while every call failed
`chain_exhausted`.

**Cost.** Boot may perform network fetches for missing GitHub modules (bounded by
`install_ms`; a dynamic plugin may also sync once after reinstall) and can take longer on
a DB-only restore; a missing module is surfaced as an error state instead of a silent
row.

**Refs.** D82, D147, D148, D199; `crates/control/src/plugins.rs`,
`crates/control/src/lib.rs`, `crates/atomic-router/src/lib.rs`;
`spec/data-shapes.md` §2 "Backup and restore" and §6 plugin ops.

**Tests.** `p17_missing_module_self_heals_from_recorded_source`,
`p17_missing_module_failed_refetch_marks_error_and_list_get_parity`.

---

## D199 — File permission hardening: `umask(0o077)` and 0700 dirs / 0600 files

*2026-12-25*

**Decision.** The router sets `umask(0o077)` at startup (`main.rs`) and boot tightens the
managed tree: `managed_dir`, `plugins/`, `models/`, `logs/`, each `plugins/<slug>/` and
its `data/` are mode `0700`; `config.toml`, `admin.token`, `run.json`, `router.sqlite3` +
`-wal`/`-shm`, `module.wasm`, plugin `/data` files and log files are `0600`. Install paths
create plugin/data dirs `0700` and write `module.wasm` `0600` (and tighten the data tree
after an install hook); config bootstrap creates the state dirs `0700` and keeps
`config.toml` `0600`; service install creates the log dir `0700` and log files `0600`
(plus `Umask 0077`/`Umask` 63 in the unit). Guest-written `/data` files inherit `0600`
from the process umask (verified for the jobs profile/resume/applications files).

**Why.** Tryouts found `~/.atomic-router` 0755, plugin dirs 0755, `module.wasm` 0644,
`profile.json`/`resume.md`/`applications.jsonl` 0644 (PII) and service logs 0644, while
docs only promised 0600 for sqlite/admin.token/config.

**Cost.** State files/dirs are no longer group/world-readable (shared-user setups must
chown/copy as the service user); a boot pass chmods existing state files (symlinks
skipped) and logs a WARN on failure.

**Refs.** D135, D136, D197; `crates/atomic-router/src/{main.rs,lib.rs,service.rs}`,
`crates/config/src/bootstrap.rs`, `crates/control/src/{lib.rs,plugins.rs}`;
`spec/security.md`, `spec/data-shapes.md` §2.

**Tests.** `p17_permissions_tightened_to_0700_and_0600`,
`p14_macos_service_install_status_uninstall_with_launchctl_shim` (log dir/file modes),
`p14_linux_service_install_status_uninstall_with_systemctl_shim`.

---

## D211 — `[mcp] require_token`: opt-in token auth on the MCP plane; `admin_connect_info.mcp_requires_token`

*2026-12-25*

**Decision.** New `[mcp] require_token = false` boot-config key (embedded default
`config/default.toml`, schema/validation, `spec/data-shapes.md` §2). When `true`:
(1) `[auth] data_tokens` must be non-empty — validation fails with config key
`mcp.require_token` (`requires at least one [auth] data_tokens entry`) when it is empty;
(2) every `/mcp` request (`initialize` included, POST and GET; `/mcp/` treated the same)
must carry `Authorization: Bearer <token>` or `x-api-key: <token>` matching one of
`[auth] data_tokens` (constant-time compare), else HTTP 401 with the data-plane
`unauthorized` OpenAI envelope (`{"error":{"message","type":"unauthorized","param":null,
"code":"unauthorized"}}`). The MCP middleware order is Host allowlist (403) → token (401)
→ method (`GET` 405 with `Allow: POST`) → body; `GET /healthz` and `GET /readyz` on the
MCP listener stay unauthenticated. With `require_token = false` the MCP plane stays
any-key (D15, D79). `admin_connect_info` (`GET /connect`) gains
`mcp_requires_token: bool` (REST/MCP parity, no new secret); `atomic-router connect`
prints an MCP-auth line when true; the Connect page shows a one-line note when true
(`ui/dist` rebuilt). `docs/self-hosting.md` LAN sample binds MCP and shows
`require_token = true` with the warning that by default `/mcp` exposes all 20 admin tools.

**Why.** `[auth] data_tokens` only gated the data plane, so a LAN MCP bind
(`0.0.0.0:8788`) exposed all 20 `admin_*` tools (settings writes, plugin install/remove,
prices, aliases, records) to anyone who could reach the port; operators need one config
switch that closes the agent-facing admin plane with the same tokens.

**Cost.** An MCP client on a `require_token = true` instance must send the data token on
every request (including `initialize`) and the admin bearer-reveal shortcut still needs
the admin token; switching requires at least one `[auth] data_tokens` entry and a restart.

**Refs.** D15, D79, D135, D136, D203, D209; `config/default.toml`,
`crates/config/src/schema.rs`, `crates/mcp/src/lib.rs`, `crates/control/src/{lib.rs,connect.rs}`,
`crates/atomic-router/src/lib.rs`, `ui/src/{lib/types.ts,pages/Connect.tsx}`;
`spec/data-shapes.md` §2/§4/§6/§7, `spec/security.md`, `skills/atomic-router-security/SKILL.md`.

**Tests.** `p8_mcp_require_token` (401 without/wrong token on `initialize`, `tools/call`
and GET; Bearer and `x-api-key` accepted; `/healthz` open; empty `data_tokens` boot
config error), `p16_connect_mcp_requires_token_flag` (flag true over REST/MCP parity,
401/200 over MCP), `config::schema::tests::mcp_auth_cors_and_rate_limit_parse_and_validate`
(`require_token` parse + validation), `p7_admin_ui` bundle string.

---

## D212 — Docs, spec and skills truth pass for D196–D210; bundled-skills cap raised to 48 KiB

*2026-12-25*

**Decision.** All user docs, spec, bundled skills and plugin skills are brought to the
merged D196–D210 behavior and v0.2.1 state: `README.md` (≤ ~120 lines, points at connect
live URLs, service, key rule, a qualified media example, jobs, backups), `docs/usage.md`,
`docs/plugins.md`, `docs/self-hosting.md` (LAN sample with MCP bound + `require_token`,
service hardening, `run.json`, backup set + self-heal, permissions, curl|sh caveat,
`[system_prompt] mcp_url`, `retention_days` × `budget_period = "total"`),
`docs/keys-needed.md`, `llms.txt`, `SECURITY.md` (0.2.x, 20 admin tools, permissions,
trust model, token scope, LAN MCP admin note); spec (`data-shapes.md`, `security.md`,
`implementation-plan.md`, `glossary.md`, L0–L4/flows, `open-questions.md` state);
the four bundled skills (`atomic-router`, `atomic-router-plugins`,
`atomic-router-security`, `add-a-plugin`) and the plugin skills where behavior changed.
The bundled-skills byte budget in `crates/mcp/src/skills.rs` (D153) is raised from 40 KiB
to **48 KiB** (49,152 bytes); the four skills stay at or below it and lean. ADR bound
headers are set to D1–D213 (D211–D213 appended by this stream).

**Why.** D196–D210 were recorded only in ADRs (plus partial spec drifts); the user docs
and skills still described v0.2.0 behavior (any-key MCP, alias without `/`, `merge_max =
64`, `GET /mcp` stream, single-label launchd, 0644 state, no `run.json`, no `require_token`
or `mcp_requires_token`), and the new `require_token` + tryout fixes no longer fit in
40 KiB without gutting the coverage.

**Cost.** Bundled skills prompt/list bytes rise at most 8 KiB (48 KiB cap); docs stay
hand-maintained against the ADR log and drift on new behavior unless updated in the same
change.

**Refs.** D153, D193, D195, D196–D210, D211; `README.md`, `docs/{usage,plugins,self-hosting,keys-needed}.md`,
`llms.txt`, `SECURITY.md`, `skills/*/SKILL.md`, `crates/provider-*/SKILL.md`,
`spec/*.md`, `spec/L3-flows/*.md`, `crates/mcp/src/skills.rs`.

**Tests.** `mcp::skills::tests::...` budget assertion (≤ 48 KiB);
`p7_admin_ui` bundle strings; `cargo test --workspace` (docs-bearing tests such as
`p13_distribution` bundled-skills count).

---

## D213 — v0.2.1 release prep: workspace/UI version 0.2.1 and `[plugins] default` ids at `v0.2.1`

*2026-12-25*

**Decision.** Workspace version `0.2.1` (`Cargo.toml`, `Cargo.lock` refreshed);
`[plugins] default` GitHub ids use tag `v0.2.1` in `config/default.toml`,
`PluginsConfig::default()`, the config default tests and the `spec/data-shapes.md` §2
default block; `ui/package.json` + `ui/package-lock.json` at `0.2.1` (SPA `ui/dist`
rebuilt for the D211 Connect note); `p13_distribution` fixture ids/outputs and the
`run.json` version fixtures in `p14_service`/`p17_ops`/`runinfo` tests updated to
`0.2.1` (no stale `0.2.0` assertions; the WIT contract stays `0.2.0`). No push, no tag.

**Why.** Release prep for v0.2.1 after the tryout-fix streams D196–D210 and D211.

**Cost.** A fresh install fetches assets from the `v0.2.1` release (the release must be
cut with those assets); existing installs unaffected until reinstall.

**Refs.** D194 (v0.2.0 prep), D147; `Cargo.toml`, `config/default.toml`,
`crates/config/src/schema.rs`, `ui/package.json`, `spec/data-shapes.md`;
`p13_distribution`, `p14_service`, `p17_ops`.

**Tests.** `config::schema` default plugin-id tests, `p13_distribution`,
full AGENTS verification sequence + conformance + `cd ui && npm ci && npm run build && npm
run typecheck`.

---

## D214 — Agents clean up build artifacts, worktrees, temp state and test services

*2026-12-25*

**Decision.** Add the repo skill `.agents/skills/housekeeping/SKILL.md` (symlinked at
`.claude/skills/housekeeping`): an actionable checklist to run after builds, tests,
tryouts, releases and worktree work — `git worktree remove` + `prune` + delete merged
branches, clean `target/` (including `target/llvm-cov-target` and `target/wasm32-wasip2`),
remove `/tmp/ar-*` / `/tmp/tryout-*` / temp `HOME` / `ATOMIC_ROUTER_INSTALL_DIR` dirs, stop
router/test services (`service uninstall`, `launchctl`, `systemctl --user`, background
servers), prune raw coverage/JSONL output while keeping reports, clean
`~/.freehand/atomic-router-work` children, verify with `du -sh target` / `df -h .` and
report what was cleaned. `AGENTS.md` carries it as an always-on rule and the `change` skill
checklist ends with it. Never delete source, `Cargo.lock`, committed `ui/dist`, docs,
reports/ADRs, the shared `~/.cargo` cache, or real user data under `~/.atomic-router`.

**Why.** Builds left 88 GB of stale git worktrees and 30 GB in the main checkout; agents
had no cleanup step and forgot it.

**Cost.** One more skill file and AGENTS/skill lines to keep true; no code or build change.

**Refs.** `AGENTS.md`, `.agents/skills/housekeeping/SKILL.md`,
`.agents/skills/change/SKILL.md`, `.claude/skills/housekeeping`.

**Tests.** None (docs/skills-only change); `cargo fmt --check` untouched.

---

## D231 — Connect key guidance separates the data plane from the MCP plane

*2026-12-25*

**Decision.** `admin_connect_info` (`client_key.note`), the `atomic-router connect`
summary and the admin UI Connect page state the **data-plane** key requirement
(`[auth] data_tokens`) and the **MCP** key requirement (`[mcp] require_token`, D211)
separately; `client_key.mode` still describes the data plane. `connect_snippets` takes
separate data-plane and MCP samples: data-plane fields use the placeholder
`<your data_token>` in required mode, while MCP `Authorization` headers use the any-key
sample `atomic-router-local` unless `mcp_requires_token` is true. The CLI always prints an
`MCP auth` line (required data token or any-key). `connect_info_json` takes a
`ConnectInfoParts` struct instead of ten positional arguments (drops the
`too_many_arguments` allow). UIs show two badges (`Data plane: …`, `MCP: …`) and adapt
Freehand/Cursor MCP headers independently of the data-plane key.

**Why.** The old copy said "the data and MCP planes require one of the configured
`[auth] data_tokens`" whenever `data_tokens` was set, but `/mcp` stays any-key unless
`[mcp] require_token = true` (default false) — contradicting README/usage/spec/security
and the same Connect card.

**Cost.** Snippets in required-data/any-key-MCP mode carry different keys for different
planes; the Connect JSON shape is unchanged (same fields, corrected contents).

**Refs.** D15, D79, D136, D190, D203, D211; `crates/control/src/connect.rs`,
`crates/atomic-router/src/lib.rs`, `ui/src/pages/Connect.tsx`, `ui/src/lib/connect.ts`,
`docs/usage.md`, `docs/self-hosting.md`, `SECURITY.md`, `skills/*`.

**Tests.** `p16_connect_rest_and_mcp_any_key_mode`,
`p16_connect_required_data_tokens_mode` (data plane placeholder, MCP any-key sample, note
text), `p16_connect_mcp_requires_token_flag`, `p16_connect_cli_summary_live_and_fallback`;
`ui/src/lib/helpers.test.ts` (`dataKeyValue`/`mcpKeyValue`).

---

## D232 — `atomic-router connect` probes `--admin-addr` before the configured listener

*2026-12-25*

**Decision.** When `run.json` is absent or stale, `connect` tries the `--admin-addr`
override first, then the configured `[listen].admin`, then a stale `run.json`'s admin
listener. `--admin-addr` help and the `connect` doc say that a live router recorded in
`run.json` is read first and the override is otherwise probed before the configured
listener.

**Why.** The code pushed the configured listener first, so with another router answering
on the configured port the override was ignored and the other router's URLs were printed.

**Cost.** None; a stale/foreign configured listener can no longer shadow an explicit
override.

**Refs.** D192, D196, D231; `crates/atomic-router/src/lib.rs`,
`crates/atomic-router/src/main.rs`.

**Tests.** `p16_connect_cli_prefers_admin_addr_override_before_configured`.

---

## D233 — Connect's Freehand sample uses a configured plugin's chat model or `<chat-model>`

*2026-12-25*

**Decision.** `ui/src/lib/connect.ts::sampleChatModel` picks the first chat model whose
plugin is `active` and has no `missing_settings`; otherwise the sample uses the
`<chat-model>` placeholder and the card tells the user to set a provider key first. The
Connect resource loads plugins alongside models.

**Why.** On a fresh keyless install the alphabetically first chat model belonged to a
plugin whose `api_key` was unset, so the copy-paste Freehand command failed with
`missing required setting api_key`.

**Cost.** One extra `admin_plugins_list` call on the Connect page; unconfigured installs
show a placeholder until a key is set.

**Refs.** D184, D186, D190, D209; `ui/src/lib/connect.ts`, `ui/src/pages/Connect.tsx`,
`spec/L3-flows/admin-ui.md`, `docs/usage.md`.

**Tests.** `ui/src/lib/helpers.test.ts` (`sampleChatModel`), `p7_admin_ui` bundle needles
(`<chat-model>`, `Data plane:`, `MCP:`).

---

## D234 — Linux systemd user unit is unique per canonical config path

*2026-12-25*

**Decision.** Mirror the macOS per-config launchd label: the systemd user unit is
`~/.config/systemd/user/atomic-router-<8 hex of SHA-256(canonical config path)>.service`
(shared hash helper with `service_label`). `service install` migrates the pre-D234 fixed
`atomic-router.service` (disable `--now`, remove, restore on failure); `uninstall` removes
the per-config unit and any legacy unit; `status` warns when the loaded unit's
`FragmentPath` is not this install's unit and when a legacy unit is present/active.
`--help` and `docs/self-hosting.md` describe the per-config unit and migration.

**Why.** A single fixed unit shared by every `--config`/`HOME` let a second install
overwrite and control the first; `status` could not warn on a mismatch because it did not
receive the config.

**Cost.** A different unit name on Linux (the system-wide `/etc/systemd/system` example in
self-hosting is unaffected); migration runs once on upgrade.

**Refs.** D182, D197; `crates/atomic-router/src/service.rs`,
`crates/atomic-router/tests/p14_service.rs`, `docs/self-hosting.md`,
`skills/atomic-router/SKILL.md`, `spec/implementation-plan.md`.

**Tests.** `p14_systemd_unit_contents` (unit name/value path uniqueness),
`p14_linux_service_install_status_uninstall_with_systemctl_shim` (legacy migration,
per-config unit file, systemctl calls).

---

## D235 — CI and release hardening: aimlapi tests, all-targets clippy, release gate

*2026-12-25*

**Decision.** The verification sequence (AGENTS.md, CONTRIBUTING.md,
`spec/implementation-plan.md`, `.github/workflows/ci.yml`) adds
`cargo test -p atomic-router-provider-aimlapi --lib`; clippy runs with `--all-targets` and
a second step lints the ten wasm guest crates on the host target
(`cargo clippy -p … --all-targets -- -D warnings`). The duplicate conformance step in CI
is removed (the crate is a workspace member). The release workflow gains a `version` job
(tag = `v[workspace.package] version` = `ui/package.json` version = `[plugins] default`
tag), `timeout-minutes` on every job, top-level `contents: read` with `contents: write`
only on the `release` job, and release jobs `needs: version`. A weekly `advisories.yml`
runs `cargo audit` and `npm audit --omit=dev`. `p13_release_version_consistency` tests the
version/tag agreement in-tree. Fixed the three existing clippy lints
(`telemetry/src/writer.rs`, `provider-atomic-mail/src/mcp.rs`, `test-plugin/src/lib.rs`).

**Why.** `provider-aimlapi`'s unit tests never ran in CI; `--all-targets` and guest crates
escaped clippy; a tag could ship a binary whose version and default plugin ids disagreed;
the workflow token was write-wide with no timeouts; no advisory scan existed.

**Cost.** CI runs ~46 more provider tests and clippy on ten more targets; the tag check
fails a release whose versions diverge.

**Refs.** D75, D106, D152, D153, D194, D212, D213; `.github/workflows/{ci,release,advisories}.yml`,
`AGENTS.md`, `CONTRIBUTING.md`, `spec/implementation-plan.md`,
`crates/atomic-router/tests/p13_distribution.rs`, `crates/telemetry/src/writer.rs`,
`crates/provider-atomic-mail/src/mcp.rs`, `crates/test-plugin/src/lib.rs`.

**Tests.** `cargo test -p atomic-router-provider-aimlapi --lib` (46 tests),
`p13_release_version_consistency`, `cargo clippy --all-targets` on the workspace and guest
crates.

---

## D236 — Unused deps removed; workspace metadata and thin-LTO release profile

*2026-12-25*

**Decision.** Drop `serde` and `switchyard-protocol` from `atomic-router-translation` and
`tracing` from `atomic-router-ingress`; drop the now-unused `switchyard-protocol` entry
from `[workspace.dependencies]`; set `unused_workspace_dependencies = "warn"`. Add
`description`, `repository`, `homepage`, `rust-version = "1.100"` to `[workspace.package]`
(inherited by the `atomic-router` binary) and `[profile.release] lto = "thin"`. `.gitignore`
drops the dead `!.env.example` negation and ignores `.idea/`, `.vscode/`, `*.profraw`,
`lcov.info` and `/coverage/`.

**Why.** The three per-crate deps were unreferenced; `cargo metadata` saw blank package
metadata; the default release profile left size on the table; housekeeping needed
coverage/editor ignores.

**Cost.** Slightly longer release builds (thin LTO); `Cargo.lock` refreshed.

**Refs.** D75, D106; `Cargo.toml`, `crates/atomic-router/Cargo.toml`,
`crates/{translation,ingress}/Cargo.toml`, `.gitignore`; the unused `proc-macro2` workspace
entry is removed too.

**Tests.** `cargo check --workspace --all-targets`, `cargo test --workspace` (dep tree
unchanged).

---

## D237 — Admin UI: friendly Overview labels, accessibility cluster, THead class merge, helper tests

*2026-12-25*

**Decision.** Overview uses `pluginLabel` (shared `pluginHelp.ts` map) instead of the
stale `pluginDisplayName` (removed). Accessibility: `Dialog` gets `aria-labelledby`/
`aria-describedby` ids, initial focus, Tab trap and focus restore; `Tabs` get
`tablist`/`tab` roles, `aria-selected`, roving tabindex and arrow/Home/End keys;
`DropdownMenu` exposes `aria-haspopup`/`aria-expanded` on its trigger and arrow-key item
navigation; `TH` defaults `scope="col"`; a shared `focusRing` class is applied to
`CopyButton`, the password/secret reveal buttons, sidebar links/theme/sign-out/menu
buttons. `THead` merges `class` via `splitProps`+`cn` (N4). Add Vitest (`npm run test`,
node environment) with pure-helper tests for `connect.ts`, `format.ts`, `status.ts` and
`pluginHelp.ts`, wired into CI and the UI docs; `ui/dist` rebuilt.

**Why.** Overview showed raw GitHub plugin ids while every other page showed friendly
names; dialog/tabs/menu/table/focus styling gaps made keyboard and screen-reader use
weak; the UI had no unit tests.

**Cost.** One dev dependency (`vitest` 4.1.12) and a ~150 ms test run in CI; bundle size
essentially unchanged.

**Refs.** D131, D132, D144, D210; `ui/src/**`, `ui/package.json`, `ui/vitest.config.ts`,
`ui/dist`, `.github/workflows/ci.yml`, `ui/README.md`, `spec/L4-tech.md`.

**Tests.** `cd ui && npm run typecheck && npm run test && npm run build` (6 helper tests);
`p7_admin_ui` bundle needles (updated for D231/D233).

---

## D238 — Bundled-skills budget raised to 64 KiB with a headroom assertion

*2026-12-25*

**Decision.** The bundled-skills byte budget in `crates/mcp/src/skills.rs` (D153, D212) is
raised from 48 KiB to **64 KiB** (65,536 bytes); the assertion reports per-skill sizes and
requires at least 1 KiB of headroom. The four bundled skills total 49,367 bytes after the
D231/D239 doc updates (16,169 bytes headroom). Spec/docs mentions updated (data-shapes §9,
architecture, vision, implementation-plan, mcp-skills flow, open-questions Q68/Q87).

**Why.** 48 KiB left 551 bytes of headroom, so any one-sentence truth fix tripped the
test; the EGM review asked for headroom or a breakdown.

**Cost.** At most 16 KiB more bundled prompt/list bytes; the assertion keeps a drift
margin.

**Refs.** D153, D212; `crates/mcp/src/skills.rs`, `skills/*/SKILL.md`, `spec/*.md`,
`docs/{architecture,vision}.md`.

**Tests.** `mcp::skills::tests::bundled_skills_are_embedded_under_router` (≤ 64 KiB,
≥ 1 KiB headroom, per-file breakdown in the failure message).

---

## D239 — EGM review 6 docs truth pass (F1–F11; ADR bounds D1–D240; D163–D164 numbering note)

*2026-12-25*

**Decision.** Fix the docs/spec findings: every API reference to the connect op is
`GET /api/v1/admin/connect` (the `/connect` UI route stays `/connect`); the admin UI stack
row says Vite 8.4.4 / TypeScript 7.1.2 (+ Vitest 4.1.12); L0 names the four bundled skills
and describes fallback chains as derived (not an admin resource); `spec/L3-flows/mcp-admin.md`
matches the body-present-only `Content-Type` rule; L4 says the default system prompt names
the four bundled skills; the "Shapes (index)" citations include later decisions; ADR bound
headers, `llms.txt`, architecture/data-shapes/implementation-plan rows read **D1–D240**
(D231–D240 appended by this stream); `docs/keys-needed.md` is written in user voice with
signup links; `skills/atomic-router` no longer says MCP admin tools need "no token" and
`skills/atomic-router-security` scopes `rate_limit_rpm`/`allowed_origins` to the data
plane. Note on numbering: **D163 and D164 are unused** (the ADR log has holes there; no
entries are renumbered — ranges covering them remain valid).

**Why.** The connect path `/connect` on the admin listener returns the SPA `index.html`
(200 HTML), silently misleading anyone curling it; the remaining findings were stale
versions, stale counts/citations and internal-voice text in the public key guide.

**Cost.** None beyond keeping the docs in sync.

**Refs.** EGM review 6 docs findings F1–F11; `docs/{usage,architecture,vision,keys-needed}.md`,
`llms.txt`, `SECURITY.md`, `spec/{L0-context,L2-components,L4-tech,data-shapes,security,implementation-plan,open-questions}.md`,
`spec/L3-flows/{admin-ui,mcp-admin,mcp-skills}.md`, `skills/*/SKILL.md`.

**Tests.** `cargo test -p atomic-router --test {p7_admin_ui,p13_distribution,p16_connect}`
(docs-bearing needles), link/citation grep sweep.

---

## D240 — Installer edge cases, `--help` client-key rule, flag/help wording

*2026-12-25*

**Decision.** `install.sh` requires `HOME` with a clear error, validates
`ATOMIC_ROUTER_START_TIMEOUT` as a positive integer (default 30), documents the
`curl | sh` failure caveat in its header/README/self-hosting, and stops printing the
duplicate `Service logs:` line. `atomic-router --help` gains a `CLIENT KEY` section
(any key e.g. `atomic-router-local` by default; `[auth] data_tokens` for the data plane;
`[mcp] require_token = true` for `/mcp`; separate admin token at
`<managed_dir>/admin.token`), the `connect` subcommand doc states the same rule, and the
`--admin-addr` flag explains its `connect` probe order (D232).

**Why.** A failed `curl` in a pipeline exits 0; a non-numeric timeout aborted with a shell
arith error; `HOME` unset failed with an unbound-variable message; `--help` never stated
the client-key rule.

**Cost.** None.

**Refs.** D152, D180, D192, D232; `install.sh`, `crates/atomic-router/src/main.rs`,
`README.md`, `docs/self-hosting.md`, `spec/implementation-plan.md`.

**Tests.** `p14_help_documents_config_ports_readiness_and_service`,
`p16_connect_cli_summary_live_and_fallback` (`--help` needles), `shellcheck install.sh`,
`p13_distribution` installer tests.

---

## D215 — MCP catalog `tools/call` enforces the `[limits] budget_usd` spend cap

*2026-12-25*

**Decision.** `McpServer::call_tool` checks `spent_since(period window) + telemetry.pending_cost_usd()`
against `[limits] budget_usd` after resolving a catalog entry and before `invoke_entry`.
When over budget it returns a tool error `{code:"budget_exceeded", details:{limit, budget_usd,
spent_usd, remaining_usd, period}}` and writes a 0-attempt `McpTool` error record; admin
ops and `search_tool` stay free. Priced entries count by their recorded cost; an entry with
no matching price rule costs 0. S-01 (High).

**Why.** The cap was data-plane only, so priced fal/monid/aimlapi catalogue tools called
over `/mcp` bypassed it. Parity with D141.

**Cost.** One extra `spent_since` query per catalog `tools/call` when a cap is set.

**Refs.** `crates/mcp/src/server.rs`, `crates/mcp/src/lib.rs` (`McpConfig.budget_*`),
`crates/atomic-router/src/lib.rs`; `spec/data-shapes.md` §2/§4; `spec/security.md`.

**Tests.** `p8_mcp_tools_call_enforces_spend_budget`.

## D216 — Boot/install latency: parallel default fetch; install no longer blocks on `sync()`

*2026-12-25*

**Decision.** `boot_default_plugins` fetches missing `[plugins] default` assets in parallel
with at most 4 worker threads, then installs them in order. A successful install of a
dynamic plugin (`catalog_ttl_s > 0`) returns after hook/describe with `synced_at = 0` and
wakes the background `catalog_sync_loop` instead of calling `sync_and_ingest` inline;
`admin_plugins_refresh` remains the explicit blocking sync-now path. `fetch_default_asset`
runs its async fetch on a private runtime when called from a plain boot worker thread.
M-5.

**Why.** First boot could stall 8 × fetch + 6 × `sync_ms` (≈20 min) before the readiness
line; dynamic catalog sync does not need to gate readiness.

**Cost.** A freshly installed dynamic plugin has its static catalog until the background
loop's sync completes (typically immediately after the wake); with `catalog_check_interval_s
= 0` only `admin_plugins_refresh` syncs. p11 install-time assertions updated to wait for
the background sync.

**Refs.** `crates/atomic-router/src/lib.rs` (`boot_default_plugins`, `fetch_default_asset`),
`crates/control/src/lib.rs` (`install_bytes`), `crates/control/src/plugins.rs`
(`install_source_locked`, `install_pending_locked`); `spec/data-shapes.md` §2,
`spec/provider-contract.md`.

**Tests.** `p6_lifecycle` (parallel-fetch barrier), `p11_dynamic_catalogs` (install marks
due; background sync + failure sets `sync_error`).

## D217 — Nested `call-plugin` shares the outer pool permit; deadline-aware nesting

*2026-12-25*

**Decision.** `ProviderHost::invoke` acquires a pool permit only when
`invocation.context.depth == 0`, waiting with `timeout_at(outer_deadline)` when the
context carries one (queue wait stays bounded by `total_ms`); a nested `call-plugin`
invocation (depth > 0) runs under the caller's permit. Nested deadlines stay
`min(dependency surface deadline, remaining outer deadline)`. H-1.

**Why.** Nested calls double-held the global semaphore; with `max_instances` small,
callers waited for a second permit while holding the first and all failed at the attempt
deadline (30–60 s). One permit per request tree removes the cycle.

**Cost.** Concurrent wasm instances can exceed `max_instances` by the nested trees
(depth ≤ 8); guest CPU/memory limits still apply per store.

**Refs.** `crates/provider-host/src/invoke.rs` (`invoke`, `InvokeStream._permit`),
`spec/data-shapes.md` §2, `spec/provider-contract.md`.

**Tests.** `p12_nested_calls_do_not_starve_a_small_pool` (32 concurrent depth-2 calls,
`max_instances = 4`).

## D218 — Catalog hot path: entry-metadata cache, keyset-paged `tools/list`, single-row `get_tool`

*2026-12-25*

**Decision.** `Db` carries a catalog write generation (bumped after every catalog
mutation); `Catalog::entry_meta()` caches `(mcp_name, local_name, description, tags)` per
generation in memory. Chat `[tools] merge` selects from that metadata and loads
`input_schema` only for the selected entries (`select_catalog_tools_for_merge` /
`apply_catalog_tools`). MCP `tools/list` page 1+ uses `list_entries_page_after` (SQL keyset
`mcp_name > cursor ORDER BY mcp_name LIMIT page+1`), and `get_tool` resolves
`search_tool`/admin in memory or reads one `entries` row by `mcp_name`. H-2.

**Why.** Every chat request, every `tools/list` page and rmcp's per-`tools/call`
`get_tool` parsed ~7.7k full `input_schema` rows behind the single SQLite mutex.

**Cost.** A small metadata cache invalidated on catalog writes; one look-ahead row per
`tools/list` page.

**Refs.** `crates/store/src/catalog.rs` (`EntryMeta`, `list_entry_meta`,
`list_entries_page_after`), `crates/store/src/db.rs` (generation, row-read counter),
`crates/catalog/src/lib.rs`, `crates/translation/src/tools.rs`,
`crates/ingress/src/tool_loop.rs`, `crates/mcp/src/tools.rs`, `crates/mcp/src/server.rs`;
`spec/data-shapes.md` §7.

**Tests.** `mcp::tools::large_catalog_tests` (5k entries: paging covers every entry once,
page 2 loads 101 rows, `get_tool` loads 1), `catalog` meta-cache invalidation test,
`store` page-load test.

## D219 — Incremental per-plugin FTS5 maintenance

*2026-12-25*

**Decision.** Entry writes update `entries_fts` only for the affected plugin: capture the
plugin's previous `mcp_name` set, delete those FTS rows, re-insert the plugin's current
entries in the same transaction (`refresh_plugin_fts_tx`). Plugin delete/incompatible
removes only its old FTS rows. The boot full rebuild (`rebuild_entries_fts`) stays. M-1.

**Why.** Every catalog write rebuilt the whole ~7.7k-entry FTS index behind the single
connection mutex.

**Cost.** Same search results (verified); FTS rows remain consistent because every
catalog write path calls the incremental helper in its transaction.

**Refs.** `crates/store/src/catalog.rs`, `crates/store/src/plugins.rs`;
`spec/data-shapes.md` §1.

**Tests.** `store::catalog::tests::fts_incremental_replace_and_delete_keep_other_plugins`.

## D220 — Atomic `module.wasm` replacement and per-plugin lifecycle lock

*2026-12-25*

**Decision.** `write_private_file` writes a unique same-directory temp file (0600),
`sync_all`s and renames over the target (rollbacks use the same helper).
`catalog::refresh::lock_plugin` is shared by lazy refresh, background sync and control's
install/update/remove/refresh paths (acquired after the lifecycle lock where both are
held; dropped before the blocking refresh sync so the re-entrant `sync_and_ingest` lock
does not deadlock). M-2.

**Why.** Truncate-in-place replacements caused torn reads (`chain_exhausted` 502), and
lazy refresh (plugin lock only) raced install/remove (lifecycle only), letting a stale
describe flip a fresh install to `status = error`.

**Cost.** One `fsync` per module write; a coherent `lifecycle → plugin` lock order.

**Refs.** `crates/control/src/lib.rs`, `crates/control/src/plugins.rs`,
`crates/catalog/src/refresh.rs`; `spec/data-shapes.md` §2.

**Tests.** `control::tests::write_private_file_is_atomic_for_concurrent_readers`;
existing lifecycle/incompatible-update tests.

## D221 — In-memory wasm module cache; blocking file reads off tokio workers

*2026-12-25*

**Decision.** `ProviderHost` caches each plugin's module bytes + sha256 (`WasmCache`),
invalidated by `ProviderHost::unload` on install/update/remove. Call sites load via
`load_module_async` (`spawn_blocking` on a miss); `compile` reuses the cached sha when the
slice is the cached module's own bytes. The dependency provider shares the cache. M-3.

**Why.** Every attempt and nested call read + sha256-hashed ~0.4–1.0 MB from disk on a
tokio worker.

**Cost.** One resident copy of each installed wasm module (≈ a few MB); invalidation is
required on every module replacement (`unload` is called in all install/remove/rollback
paths).

**Refs.** `crates/provider-host/src/pool.rs` (`WasmCache`), `crates/provider-host/src/lib.rs`,
`crates/provider-host/src/invoke.rs`, `crates/ingress/src/*.rs`, `crates/mcp/src/server.rs`,
`crates/catalog/src/refresh.rs`, `crates/control/src/plugins.rs`.

**Tests.** `provider-host::pool::tests::wasm_cache_returns_cached_sha_for_its_own_bytes_and_invalidates`.

## D222 — Admin token re-read fails closed

*2026-12-25*

**Decision.** `Control::current_admin_token()` returns `Option<String>`; a missing,
unreadable, empty or malformed `<managed_dir>/admin.token` yields `None`, logs a WARN
naming the file and `atomic-router rotate-admin-token`, and `admin_token_matches` returns
false (REST admin and the MCP reveal shortcut are 401). S-03.

**Why.** Deleting/truncating the token file left the stale boot token valid until restart.

**Cost.** If the token file is temporarily unreadable admin requests fail until the file
is valid again; no stale-token fallback.

**Refs.** `crates/control/src/lib.rs`; `spec/security.md`.

**Tests.** `p8_admin_token_file_fails_closed`.

## D223 — Host-side memory bounds: table limits, stream caps, bounded channels

*2026-12-25*

**Decision.** Store limits pair `memory_size` with `table_elements = memory_mib × 1024`,
instances 16, tables 16, memories 8 and `trap_on_grow_failure(true)`. Stream pipes use a
bounded 64-chunk channel with backpressure (`ChannelConsumer` returns `Pending` when
full); a nested `call-plugin` stream is collected up to 64 MiB and then fails
`provider_error {502, stream_overflow}`; `http-fetch` keeps its 64 MiB response cap while
reading chunk-by-chunk; guest `log` messages are capped at 8 KiB with control characters
replaced. Specs now state these exact caps instead of an absolute 256 MiB claim. S-04/M-6.

**Why.** `StoreLimits` covered linear memory only; host buffers were unbounded and the
docs overstated the memory bound.

**Cost.** A slow stream consumer applies backpressure to the guest; nested streaming
dependencies beyond 64 MiB fail.

**Refs.** `crates/provider-host/src/invoke.rs`, `crates/provider-host/src/realtime.rs`,
`crates/provider-host/src/host_api.rs`; `spec/security.md`, `spec/data-shapes.md` §2.

**Tests.** `provider-host::host_api::tests::log_messages_are_bounded_and_single_line`;
existing stream/realtime suites.

## D224 — Cumulative `cpu_budget_ms` per invocation

*2026-12-25*

**Decision.** A store's CPU epoch callback decrements one shared remaining-tick counter
created at store creation; `InvokeStream::next_item` only re-bases the epoch deadline
(idle wall time does not consume CPU budget) and never refills the remaining ticks.
Realtime sessions likewise no longer refill per event. M-7.

**Why.** Re-arming per streamed item / realtime event meant a plugin could burn
`cpu_budget_ms` per event (total guest CPU effectively unbounded up to `total_ms`).

**Cost.** Long streaming/realtime invocations are bounded by one `cpu_budget_ms` total;
a healthy long stream that used to exceed 5 s total CPU without trapping now traps.

**Refs.** `crates/provider-host/src/invoke.rs` (`HostState.cpu_remaining`,
`arm_cpu_budget`), `crates/provider-host/src/realtime.rs`; `spec/security.md`,
`spec/data-shapes.md` §2.

**Tests.** Architecture/unit coverage via existing timeout/conformance CPU tests (a hot
stream fixture would require changing `crates/test-plugin/src/lib.rs`).

## D225 — Scheme-aware descriptor `hosts` allowlist

*2026-12-25*

**Decision.** Descriptor `hosts` entries accept an optional `http://`/`https://`/`ws://`/
`wss://` scheme before `hostname[:port]` (validated in `shared::validate`). A
scheme-qualified entry matches only that request scheme; a bare entry keeps the existing
any-scheme/any-port (or exact-port) behaviour. `url_allowed` applies the same rule to
initial requests, redirects and `ws-connect`. S-05.

**Why.** A host intended for HTTPS could be used with `http://`/`ws://`, downgrading
bearer keys/plaintext traffic.

**Cost.** Additive; existing bare-host descriptors behave as before.

**Refs.** `crates/shared/src/validate.rs`, `crates/provider-host/src/host_api.rs`;
`spec/provider-contract.md` host grammar, `spec/security.md`, `spec/data-shapes.md` §9.

**Tests.** `host_api::tests::allowlist_matching` (scheme matrix), `shared::validate`
`host_rules` (scheme-qualified accepted, bad schemes rejected).

## D226 — `[limits] rate_limit_rpm` and `[cors] allowed_origins` on `/mcp`

*2026-12-25*

**Decision.** The `/mcp` middleware applies the same fixed-window `rate_limit_rpm` limit
keyed by the presented `Authorization: Bearer`/`x-api-key` token (`"anonymous"` when
absent; 429 OpenAI envelope + `Retry-After`), handles `OPTIONS` preflight before auth when
`allowed_origins` is non-empty, and adds CORS headers to `/mcp` responses/errors. S-06.

**Why.** LAN `require_token` deployments had no throttling of token attempts and browser
MCP clients failed CORS preflight; the docs implied both applied to exposed routers.

**Cost.** One in-memory fixed-window counter on the MCP state.

**Refs.** `crates/mcp/src/lib.rs` (`McpConfig`, `McpRateLimiter`, middleware),
`crates/atomic-router/src/lib.rs`; `spec/data-shapes.md` §2/§7, `spec/security.md`.

**Tests.** `p8_mcp_rate_limit_and_cors`.

## D227 — Sanitize upstream error text before it becomes `error_message`

*2026-12-25*

**Decision.** `RouterError::provider_error` sanitizes the provider message through
`shared::text::sanitize_error_text`: control characters/newlines become spaces, whitespace
collapses, and the result is capped at 200 chars (`…` when truncated). Records/CSV keep
that bounded upstream error text; the docs state it may contain provider-echoed content.
S-07 (record storage itself — `telemetry/src/writer.rs` — is owned by K-ux; sanitization
happens where provider errors are constructed).

**Why.** Raw upstream bodies (500 chars, newlines/control chars, echoed prompt text) were
persisted verbatim while docs promised "never content or secrets".

**Cost.** Provider error messages longer than 200 chars are truncated; message wording
shown to clients is sanitized.

**Refs.** `crates/shared/src/text.rs`, `crates/shared/src/error.rs`;
`spec/security.md`, `spec/data-shapes.md` §1/§8.

**Tests.** `shared::error::tests::provider_error_sanitizes_message_and_caps_length`,
`shared::text::sanitize_tests::sanitize_error_text_strips_controls_and_caps`.

## D228 — Bounded streaming GitHub fetch and shared HTTP client

*2026-12-25*

**Decision.** `github_fetch(url, budget, max_bytes)` reads the response with `chunk()`,
fails early when `Content-Length` exceeds the cap or while streaming past it, and uses a
process-wide `reqwest::Client` (redirects still manual, token still base-origin only).
`fetch_plugin`/`fetch_default_asset` pass `max_plugin_bytes`; `github_latest_tag` uses an
8 MiB metadata cap. The `http_fetch` host call also reuses a shared client and follows
redirects manually, re-checking the host allowlist per hop; `ws-connect`/`ws-handle.send`
carry 30 s host timeouts. S-09/M-4/L-8.

**Why.** `Response::bytes()` buffered an unbounded body before the size check; a new
client per fetch/host call lost connection reuse; WS calls had no own timeout.

**Cost.** Redirect handling is manual in both paths (same semantics: ≤10 hops, method
downgrade on 301/302/303).

**Refs.** `crates/control/src/plugins.rs`, `crates/atomic-router/src/lib.rs`,
`crates/provider-host/src/host_api.rs`.

**Tests.** `control::tests::github_fetch_caps_the_body_early` (Content-Length and
streaming caps).

## D229 — `jobs_send_resume` confirmation is bound to its preview hash

*2026-12-25*

**Decision.** The preview call computes `preview_hash = sha256(canonical{to, subject,
body, resume_hash, attachment{filename,bytes}, job_id, company})`, returns it, and stores
it with `created_at` in `/data/.pending-send.json` (0600). `confirm:true` requires a
`preview_hash` argument equal to the hash of the current arguments and to the stored
preview; it must be ≤ 30 minutes old. A bare `confirm:true`, changed content or a stale
preview is `invalid_request` with a clear message. The `jobs` skill documents the
`preview_hash` requirement. S-02.

**Why.** `confirm:true` alone sent without any preview and could confirm content different
from what the user saw.

**Cost.** One extra argument on confirm and a small `/data` file; callers must pass the
returned `preview_hash`. The direct `atomic-mail` catalog tools remain skill-advisory.

**Refs.** `crates/provider-jobs/src/tools.rs`; `skills/jobs/SKILL.md` (one-line note);
`spec/security.md`.

**Tests.** `provider-jobs` unit tests: preview→confirm flow, bare confirm, content
mismatch, stale (>30 min), duplicate/resend, permissions.

## D230 — Cheap Low findings: engine ticker, install rollback parity, records N+1, alias race; deferred items

*2026-12-25*

**Decision.** (L-1) `engine::build_engine` returns one process-wide `OnceLock<Engine>` and
starts one epoch ticker thread. (L-6) `install_bytes` snapshots the previous
record/catalog/module and restores it on a hook failure, matching
`install_source_locked`. (L-4) `records_list` fetches first attempt entries for all
MCP-tool records in one `first_attempt_entries` query instead of one `list_attempts` per
row. (L-5) `models.name` is recomputed from aliases inside the plugin install/refresh and
model-replace transactions. (L-7) the realtime pre-upgrade lazy refresh is wrapped in a
`first_event_ms` deadline. **Deferred:** L-2 (Switchyard encode errors are still swallowed
in `translation/src/chat.rs`; emitting an error frame changes stream-error semantics and
deserves its own change), L-3 (descriptor size still measured by one serialization pass;
no extra allocation reduction without changing the validate API), M-8 (guest helper
deduplication / `provider-jobs` split — large refactor, K-ux/next change), and the Nits
(tighten depth cap 4, telemetry writer redaction — K-ux owns `telemetry/src/writer.rs`).

**Why.** Safe, localized fixes with clear wins; deferred items are risky or owned
elsewhere.

**Cost.** Minimal.

**Refs.** `crates/provider-host/src/engine.rs`, `crates/control/src/lib.rs`,
`crates/control/src/records.rs`, `crates/store/src/{catalog,plugins,records,aliases}.rs`,
`crates/ingress/src/realtime.rs`.

**Tests.** `store::catalog::tests::replace_models_recomputes_aliases_in_the_same_transaction`,
existing engine/host and records suites.

---

## D241 — Test-only seams and graceful teardown to make coverage measurable

*2026-12-25*

**Context.** EGM review 6 measured the host workspace with `cargo llvm-cov`: the
integration harness stopped every router child with SIGKILL, so the LLVM profile runtime
never flushed and the run reported 51.67 % lines (0 % on the ingress/mcp/control files
the suite exercises) instead of the real ~86 %. Provider dynamic-catalog sync had no
host-target tests for fetch/pagination/pricing/cap logic, translation decode of
tool/image/`tool_choice` blocks was untested, and provider-host `http_fetch`/`ws-connect`
limits plus admin/ingress/MCP error branches had no coverage.

**Decision.**
- Router children in tests stop gracefully: SIGTERM, wait up to 3 s (10 s in `p17`), then
  SIGKILL (`tests/harness.rs::terminate_child`, used by `Harness::kill`/`Drop`,
  `p14_service::Running::drop`, `p17_ops::Router::{stop,terminate,Drop}`).
- `scripts/coverage.sh` runs the corrected `cargo llvm-cov --workspace` with the eleven
  guest crates excluded (the AGENTS.md host list); the docs/CI stream should reference it.
- Provider sync seams are test-only injection points: `provider-fal`, `provider-openrouter`
  and `provider-monid` take a `HostFetch` closure (production: `host_api::http_fetch`) and
  keep snapshot paths parameterized; keyed-sync tests script canned pages, cursors,
  pricing prose, caps and error mappings. `provider-jev::catalog` gets path-parameterized
  `load_snapshot_at`/`write_snapshot_at`.
- `test-plugin` reuses its existing `behavior` setting for the opaque `tool` surface:
  `trap` traps and `error` returns a 500 provider error, so MCP error mapping is
  testable without a new descriptor setting (keeps the descriptor settings count at 4).
- Tests must not rely on the fixed `127.0.0.1:18080` install stub silently: it is bound
  once per binary through `support::spawn_install_stub` and a bind failure panics with the
  port and OS error. Nested `cargo build` calls in `p11`/`p12` strip the llvm-cov rustc
  wrapper env and include cargo stderr on failure.

**Cost.** The seams are internal function parameters in provider guests; no wire format,
contract or runtime behaviour changes. `scripts/coverage.sh` is a new script (docs owned
by the docs stream).

**Refs.** `crates/atomic-router/tests/{harness.rs,support/mod.rs,p11_dynamic_catalogs.rs,p12_dependencies.rs,p14_service.rs,p17_ops.rs,p19_admin_rest_errors.rs,p20_ingress_failures.rs,p21_mcp_errors.rs}`,
`crates/provider-{fal,openrouter,monid}/src/*`, `crates/provider-jev/src/catalog.rs`,
`crates/test-plugin/src/lib.rs`, `crates/provider-host/tests/host_api_limits.rs`,
`crates/translation/tests/decode_goldens.rs`, `crates/conformance/tests/cli.rs`,
`scripts/coverage.sh`; EGM review 6 coverage report F1–F14.

**Tests.** `cargo test --workspace <AGENTS.md excludes>` (62 test binaries green, includes
`p19`–`p21`, `host_api_limits`, `decode_goldens`, conformance `cli`), the seven provider
`--lib` suites, `cargo test -p atomic-router-conformance`; corrected coverage
`cargo llvm-cov --workspace <excludes> --summary-only` = 86.57 % lines / 85.90 %
functions (branch run: 71.39 %); conformance crate 73.11 % lines (its CLI 100 %).

---

## D242 — v0.3.0 prep and the three v0.2.1 acceptance lows

*2026-12-25*

**Decision.**
- `atomic-router service status` / `service install` are best-effort when the config is
  syntactically invalid: `bootstrap::load` errors are caught in `service::run`, a
  `warning: config error: …` is printed to stderr, the config path resolves like the
  router's (`--config` or `~/.atomic-router/config.toml`) and the managed dir falls back
  to `$HOME/.atomic-router`, then `status` still prints installed/loaded/running, live
  addresses or crash-loop note + log tail, and `install` still writes the unit. Other
  service actions still return the config error.
- `admin_plugins_refresh` resolves short plugin references through `resolve_plugin_ref`
  like the other plugin ops: `/plugins/fal/refresh` works; an unknown ref is 404
  `not_found` with `details.candidates`, an ambiguous ref 409 `conflict`.
- `search_tool` (`Db::search_entries_fts`) weights `bm25` with name/tags at 8×
  description (`bm25(entries_fts, 1.0, 8.0, 1.0, 8.0, 0.2)` for `mcp_name, name,
  description, tags, schema_text`) and uses prefix phrases only for tokens ≥ 4 chars
  (shorter tokens are exact phrases, so `cat` no longer matches `catalog`/`category`).
  Priced-first ordering, OR terms, the zero-result hint, and `mcp_name`/`sort_price`
  tie-breaks stay.
- Version v0.3.0: workspace `Cargo.toml` + `Cargo.lock`, `ui/package.json` +
  `ui/package-lock.json`, `config/default.toml` `[plugins] default` ids (`v0.3.0`),
  `PluginsConfig::default()` and its config tests, `p13_distribution` fixtures (version
  output, run.json, installer assertions), `runinfo` unit fixture, and the
  `spec/data-shapes.md` default block. The WIT contract stays `0.2.0`.

**Why.** The v0.2.1 acceptance run (10/10 pass) left three low-severity defects, and the
next release is v0.3.0 after D215–D241.

**Cost.** `status`/`install` can succeed with a broken config (the router then logs the
config error); `search_tool` is slightly less forgiving for 2–3 char tokens; plugins must
be fetched from the `v0.3.0` release assets on a fresh boot.

**Refs.** `crates/atomic-router/src/service.rs`, `crates/control/src/plugins.rs`,
`crates/store/src/catalog.rs`, `crates/config/src/schema.rs`, `config/default.toml`,
`ui/package.json`, `Cargo.toml`, `spec/data-shapes.md`; acceptance report
`~/.freehand/atomic-router-work/accept-v0.2.1/report.md` defects 1–3.

**Tests.** `p17_service_status_and_install_tolerate_an_invalid_config`,
`p14_macos_service_install_status_uninstall_with_launchctl_shim` /
`p14_linux_service_install_status_uninstall_with_systemctl_shim` (invalid-config cases),
`p1_admin_plugins_refresh` (candidates + slug refresh),
`p18_admin_plugin_short_refs_and_empty_body_content_type` (refresh short refs),
`p11_search_tool_boosts_name_tags_and_exact_short_tokens`,
`store::catalog::tests::search_boosts_name_tags_and_matches_short_tokens_exactly`.

---

## D243 — Verification-gate drift repair, CI coverage job and docs/spec/skills truth pass

*2026-12-25*

**Decision.**
- Merge drift fixed: `host_api_limits` initializes the D224 `HostState.cpu_remaining`
  field; `p11_dynamic_catalogs` uses a `tokio::sync::Mutex` for its env lock (no guard
  held across `.await`); the `host_api_limits` redirect assertions match D228's manual
  redirect re-check (`redirect target is not in the plugin's allowlist`, `too many
  redirects` instead of reqwest's `error following redirect`).
- `.github/workflows/ci.yml` gains a `coverage` job (same excludes and ten wasm builds,
  `taiki-e/install-action@cargo-llvm-cov`, `scripts/coverage.sh --summary-only`).
- Docs/spec/skills truth pass for D215–D241: `README.md` (123 lines), `docs/usage.md`,
  `docs/plugins.md`, `docs/self-hosting.md`, `docs/keys-needed.md`, `SECURITY.md`
  (0.3.x, hosted-tool cap, error sanitization, scheme-aware hosts, fail-closed admin
  token, confirmation binding), `llms.txt` (ADR bound D1–D244 + coverage script), the
  four bundled skills (51,875 B ≤ 64 KiB), `docs/architecture.md` / `docs/vision.md`,
  and `spec/*` (ADR bound D1–D244, manifest for `p19`–`p21`,
  `provider-host/tests/host_api_limits.rs`, `translation/tests/decode_goldens.rs`,
  `conformance/tests/cli.rs`, `ui/vitest.config.ts`, `scripts/coverage.sh`;
  implementation-plan test list and verification order aligned with AGENTS.md;
  `spec/security.md` header). `AGENTS.md` and `CONTRIBUTING.md` add `npm run test` and
  the coverage script.

**Why.** The three merged EGM streams left spec/docs behind D215–D241 and two test
targets failed under `--all-targets` clippy / the workspace suite.

**Cost.** CI has a second (coverage) job; no runtime change.

**Refs.** `.github/workflows/ci.yml`, `scripts/coverage.sh`, `README.md`, `SECURITY.md`,
`AGENTS.md`, `CONTRIBUTING.md`, `docs/*.md`, `spec/*.md`, `skills/*/SKILL.md`,
`crates/provider-host/tests/host_api_limits.rs`,
`crates/atomic-router/tests/p11_dynamic_catalogs.rs`.

**Tests.** Full host verification sequence green (D244).

---

## D244 — v0.3.0 verification gate

*2026-12-25*

**Decision.** Record the v0.3.0 gate run on this tree (no tag, no push): `cargo fmt
--check`; host `cargo clippy --workspace <11 excludes> -- -D warnings` and `--all-targets
-D warnings`; guest-clippy (ten wasm crates, `--all-targets`); `cargo check --workspace
--all-targets <excludes>`; all ten wasm builds; the eight provider `--lib` suites (240
tests: aimlapi 46, openrouter 26, fal 28, monid 36, hirebase 29, atomic-mail 25, jev 20,
jobs 30); the host workspace suite (394 passed, 0 failed, 62 test binaries) and
`cargo test -p atomic-router-conformance` (10 passed: 5 unit, 3 CLI, 1 test-plugin, 1
network); `cd ui && npm ci && npm run build && npm run typecheck && npm test` (6 passed);
`shellcheck install.sh`; `bash -n scripts/coverage.sh`; `cargo run -p atomic-router --
--help` and `--version` (0.3.0). `target/` is kept for the next verification.

**Why.** Release-gate evidence for v0.3.0; the D241 coverage script is wired into CI and
syntax-checked locally, its full instrumented run is left to the CI coverage job.

**Cost.** None.

**Refs.** `spec/implementation-plan.md` "Verification commands", D242, D243.

---

## D245 — v0.3.1: zero-price MCP tools bypass the budget gate, plugin remove short refs, version v0.3.1

*2026-12-25*

**Decision.**
- MCP catalog `tools/call` skips the `[limits] budget_usd` gate when the resolved entry's
  effective price is zero: `shared::price::is_zero_price` is true when no rule has a
  positive rate (`per > 0`, `rate > 0`), covering a zero-rate rule and the empty rule list.
  Zero-priced tools (e.g. the `jobs` provider's `jobs_profile`) always run even over the
  cap; priced entries, including Hirebase/Monid entries with a zero `calls` rate plus a
  positive `usd` rule, keep the gate and return `budget_exceeded` before invoking the
  plugin (D215).
- `DELETE /api/v1/admin/plugins/{plugin_id}` (`remove_plugin`) resolves a short plugin
  reference through `resolve_plugin_ref` like get/refresh/settings (D203): exact id/key
  stays unchanged, unique slug/asset stem/short name resolves, unknown is 404 `not_found`
  with `details.candidates`, ambiguous is 409 `conflict` with `details.candidates`.
- Version v0.3.1: workspace `Cargo.toml` + `Cargo.lock`, `ui/package.json` +
  `ui/package-lock.json`, `config/default.toml` `[plugins] default` ids (`v0.3.1`),
  `PluginsConfig::default()` and its config tests, `p13_distribution` fixtures (version
  output, `run.json`, installer assertions), `p14_service`/`p17_ops`/`runinfo` fixtures
  and the `spec/data-shapes.md` default block. The WIT contract stays `0.2.0`; `ui/dist`
  is unchanged.

**Why.** The v0.3.0 acceptance run found exactly two defects: free MCP catalog tools were
blocked once the spend budget was reached, and plugin removal only accepted the exact id;
cut v0.3.1 with both fixed.

**Cost.** Zero-price entries are not budgeted; plugin remove accepts short references (with
the same 404/409 behaviour as the other plugin routes); fresh boots fetch `v0.3.1` release
assets.

**Refs.** `crates/mcp/src/server.rs`, `crates/shared/src/price.rs`,
`crates/control/src/plugins.rs`, `crates/config/src/schema.rs`, `config/default.toml`,
`Cargo.toml`, `Cargo.lock`, `ui/package.json`, `ui/package-lock.json`,
`crates/atomic-router/src/runinfo.rs`, `crates/atomic-router/tests/{p8_security_ops.rs,p13_distribution.rs,p14_service.rs,p17_ops.rs,p18_api_fixes.rs,p19_admin_rest_errors.rs}`,
`spec/data-shapes.md`, `spec/security.md`, docs headers.

**Tests.** `shared::price::tests::zero_price_covers_zero_rate_and_empty_rules`,
`p8_mcp_tools_call_enforces_spend_budget` (over budget: zero-rate and empty-rule calls
succeed, priced returns `budget_exceeded`),
`p18_admin_plugin_short_refs_and_empty_body_content_type` (remove short ref, unknown 404
candidates), `p19_admin_ambiguous_plugin_short_reference_is_409_with_candidates` (remove
ambiguous 409, exact slug remove).

---

## D246 — Manager workflow skill: orchestrate big work into waves with isolated children, gates and adversarial review

*2026-12-26*

**Decision.** The way this project's large work has actually been run — manager keeps the map,
child sessions do design, implementation, integration, acceptance and review — is codified
as a repo skill, `.agents/skills/manager/SKILL.md` (symlinked at `.claude/skills/manager` and
listed in `AGENTS.md`). It is deliberately **principles, not directions**: context is the
budget; decide load-bearing unknowns; share context then isolate writes (disjoint ownership
is what makes parallel writers safe); waves not a swarm; the brief is the product; one
worktree/branch/prompt/log per child; evidence in / evidence out; integration is a stage;
real-user and fresh-context adversarial review on the published artifact; release
discipline; close the loop (decisions, logs, housekeeping). A short Mechanics section records
only the harness-neutral how (non-interactive child sessions, prompt files outside the repo,
union-merged append-only logs, rebuilt generated files) with the Freehand invocation as an
example.

It is not for small or fast tasks: a one-file fix is done directly. Its principles synthesize
this session's workflow with external practice — Anthropic's orchestrator-workers pattern
and multi-agent research lessons (workers need objective, output format, boundaries, and
compress context back to the lead), Cognition's context-engineering principles ("share
context, actions carry implicit decisions" → parallel writes need a shared plan and, in
practice here, exclusive ownership), and LangChain/AWS notes on subagents as context-bloat
relief.

**Why.** The workflow produced v0.1.0–v0.3.1 across dozens of child sessions (design →
parallel implementation → integration → 6 persona tryouts → EGM review 6 → fix waves →
acceptance) and repeatedly turned multi-hour, multi-stream work into validated releases. It
should be reusable without re-deriving it, and the repo's own agent rules (ADRs, docs truth,
ledger) still apply to the merged result.

**Cost.** One more skill to keep honest (a pointer, not a duplicate of the change flow); the
principles are deliberately tool-agnostic so a different harness needs its own mechanics.

**Refs.** `.agents/skills/manager/SKILL.md`; `.claude/skills/manager`; `AGENTS.md`;
Anthropic orchestrator-workers (platform.claude.com/cookbook/patterns-agents-orchestrator-workers)
and multi-agent research system (anthropic.com/engineering/multi-agent-research-system);
Cognition "Don't Build Multi-Agents" and "Multi-Agents: What's Actually Working"
(cognition.com/blog); `docs/research/` (prior art notes).

**Tests.** None (documentation); the skill is reviewed by reading it against the workflow
above and the change flow's existing rules.

---

## D247 — Auto-update: GitHub release check, signed staged binary, apply/restart (exit 75 or execv), crash-loop guard, plugin update

*2026-12-26*

**Decision.** The router updates itself from its GitHub releases with one background task
and four admin ops. **Check.** Stable channel (default) reads the tag from the existing
`github_latest_tag` web redirect (`https://github.com/<repo>/releases/latest` → 302 → tag)
and builds deterministic asset URLs `releases/download/<tag>/<asset>` — no API quota;
`channel = "prerelease"` lists `GET /repos/<repo>/releases?per_page=10` with `ETag` /
`If-None-Match` (304 keeps state). `ATOMIC_ROUTER_GITHUB_API_BASE_URL` (default
`https://api.github.com`) is the test seam next to the existing
`ATOMIC_ROUTER_GITHUB_BASE_URL`; `ATOMIC_ROUTER_GITHUB_TOKEN` is sent only to GitHub
origins and never logged or returned. The asset is matched from the **compile-time**
target triple captured by `build.rs` (`ATOMIC_ROUTER_TARGET`) —
`atomic-router-x86_64-unknown-linux-gnu.tar.gz`, `atomic-router-aarch64-apple-darwin.tar.gz`,
`atomic-router-x86_64-apple-darwin.tar.gz`; any other target is `unsupported_platform`
(no "closest" asset; no Linux aarch64 in v0.4.0). **Verify (fail closed).** Download
`SHA256SUMS` + `SHA256SUMS.minisig`; verify the Ed25519 minisign signature over
`SHA256SUMS` with the embedded public key (`crates/update/src/pubkey.rs`) and require the
trusted comment `atomic-router <tag>` (binds the tag); `[update] minisign_pubkey` overrides
the key for forks; then the asset's SHA-256 from `SHA256SUMS`, the GitHub asset `digest`
when the API path carries one, and finally run the staged binary `--version` (5 s timeout,
no config) expecting exactly `atomic-router <version>`. The release workflow signs
`SHA256SUMS` with `minisign -S -E -m SHA256SUMS -t "atomic-router ${TAG}"` after checksums
and uploads `SHA256SUMS.minisig`; the secret `MINISIGN_SECRET_KEY` is a GitHub secret
(absent secret → the step fails in CI, releases cannot be unsigned). **Stage.**
`<managed_dir>/updates/` (0700): `state.json` (0600), `.lock`, `<version>/` with the asset,
`SHA256SUMS`, `SHA256SUMS.minisig` and the extracted `atomic-router` (0755), `previous/`
with the last-known-good binary. Downloads stream to `<asset>.part` (0600) and are renamed
on complete; caps: asset 128 MiB, extracted binary 256 MiB, `SHA256SUMS` 1 MiB, signature
64 KiB; strict tar extraction (exactly one regular file named `atomic-router`, no absolute
or `..` paths, entry and size caps); state writes are temp + rename + fsync; one staged
version at a time. **Apply/restart.** `POST /update/apply` returns 202
`{status:"applying", from_version, to_version, restart, restart_in_ms}` and schedules the
restart ~300 ms later: stop accepting, drain in-flight requests up to `[update]
drain_timeout_s` (10 s), copy the staged binary to a sibling temp in the install directory
(0755, fsync), rename over the running executable (the running inode survives), then
service mode (`XPC_SERVICE_NAME`, or `INVOCATION_ID`/`JOURNAL_STREAM`) exits **75** and
the supervisor restarts it (launchd `KeepAlive`, systemd `Restart=on-failure`), while a
foreground process `execv`s the new binary with the original argv. No helper, no
`SO_REUSEPORT`, no `systemctl`/`launchctl` call from inside — strict stop-then-start, so
the configured ports are free and no busy-port fallback fires. **Crash-loop guard.**
`pending {from_version, to_version, boots, backup_path, started_at}` is written before the
rename; each boot increments `boots`; after more than 2 failed boots the previous binary
is restored, `rolled_back` recorded and the process exits 75 again; a successful readiness
clears `pending`. **Plugins.** With `[update] update_plugins = true`, after the binary
restart each installed plugin whose `source_ref` is exactly
`github:aimlapi/atomic-router:v<old>:<asset>` is reinstalled from the new tag through the
existing install path; a failure keeps the old wasm and records `plugin_error` — it never
rolls the binary back and never rewrites `config.toml`. **Background.** One task after
readiness: first check 90 s + jitter 0–90 s, then every `check_interval_s` (86400) ±
jitter 0–30 min, single-flight; failures back off 1 h → 24 h (±10 %, honouring
`Retry-After` / `x-ratelimit-reset`); a found update auto-downloads once;
`enabled = false` disables everything, `check_interval_s = 0` keeps manual checks.
State machine: `idle | checking | available | downloading | staged | applying | error`
plus the `rolled_back` flag; `ignored_version` suppresses one exact version. **Surfacing.**
Admin ops 21–24 (`admin_update_info` `GET /update`, `admin_update_check` `POST
/update/check`, `admin_update_apply` `POST /update/apply`, `admin_update_ignore` `POST
/update/ignore`); agent-visible `update` object in the `search_tool` and
`admin_connect_info` JSON text only when a newer/staged version exists;
`_meta["io.atomic-router/update"] = {available, version, staged}` on every successful
`tools/call` result when known; one static sentence in `INSTRUCTIONS` naming
`admin_update_info`. Admin UI: a global update banner (available/downloading → staged
"Restart & update" + Release notes link + Later + Skip this version → applying → updated),
"Check now" and "Last checked" in Settings; no blocking modal, no auto-restart. Not in
v0.4.0: sticky `last_bound` fallback ports (the UI hint says to run `atomic-router
connect`), Windows, delta/resumable downloads, release-note rendering, in-process Sigstore.

**Why.** The router is installed as a user service with a fixed binary path and GitHub
release assets; polling the releases page every day is polite (no unauthenticated REST
quota on the stable path) and the existing install path already pins
`github:org/repo:tag:asset`. `SHA256SUMS` alone is not a signature (a CDN/repo tamper
changes both asset and sums); Ed25519 minisign over `SHA256SUMS` with a version-bearing
trusted comment costs one CI step and a ~200-line verifier, and fail-closed is safe
because the old binary keeps serving. Service supervisors restart on non-zero exit
(exit 75) and a foreground run needs no supervisor (execv); refusing `SO_REUSEPORT`
avoids two processes serving the same SQLite database. The crash-loop guard is the
smallest thing that makes replacing a running binary safe: a staged binary that passes
`--version` can still fail to boot. Plugins are pinned to the old tag in the user's
written `config.toml` (`[plugins] default` was copied on first boot), so binary-only
updates would leave provider fixes behind. Research: `r1-auto-update` (state machine,
GitHub etiquette, minisign Ed25519 vs SLH-DSA 2.x default, trusted-comment downgrade
argument, exit-code/execv comparison, `_meta` vendor-key legality in MCP 2026-07-28).

**Cost.** A new host crate (`atomic-router-update`), a minisign keypair to guard
(`MINISIGN_SECRET_KEY` + public key in the repo), a release-workflow signing step, exit
75 semantics in `main.rs`, a second state directory under the managed dir, and a restart
that briefly drops the listeners and in-flight streams after `drain_timeout_s`. A failed
release cannot be patched without a new tag (key rotation is a release). Update text is
never rendered as HTML (release notes are an external link).

**Refs.** `spec/data-shapes.md` §2 `[update]`, §6 (`UpdateInfo`, ops 21–24), §7 (MCP
`_meta` and `update` fields); `spec/security.md` (update trust model);
`docs/usage.md` "Updates"; `docs/self-hosting.md` (update state, signing, release
workflow); `crates/update/` (package `atomic-router-update`); `.github/workflows/release.yml`;
`crates/atomic-router/src/{main.rs,lib.rs,runinfo.rs}`; `crates/control`, `crates/mcp`;
research `v04/research/r1-auto-update/report.md`; D152 (GitHub ids), D180 (busy-port
fallback), D196 (`run.json`), D197 (service units), D248 (`timeout_ms` rebuild note).

**Tests.** `crates/update` unit tests: semver compare (tags like `v0.4.0`, prerelease
ordering, non-semver ignored); target→asset mapping (three triples + unknown);
minisign verification fixtures (valid, wrong key, wrong trusted comment, missing
`.minisig`, tampered asset → `last_error.kind = signature|checksum`, no replace); tar
extraction strictness; state round-trip and version dir cleanup; boot-guard counter and
rollback. Integration (`crates/atomic-router/tests`): fake GitHub web/API server (stable
redirect → tag → sums → asset, prerelease ETag/304, 403 + `Retry-After`, 404 then 200 with
token, token never sent off-origin); `admin_update_info/check/ignore/apply` REST↔MCP
parity, 409 `update_not_staged`, 202 body; restart: service env → exit 75, foreground
`execv`, `run.json` removed and rewritten; two failed boots restore the previous binary;
plugin refresh from the old tag; MCP `_meta["io.atomic-router/update"]` and the `update`
field present only when a newer version exists; UI vitest for banner states. `p13`
release-consistency test keeps `[plugins] default` on the release tag.

---

## D248 — Streaming keepalive and the timeout model: per-format keepalive frames, content vs wire commit, new defaults, per-entry `timeout_ms`, opt-in per-request headers

*2026-12-26*

**Decision.** **Keepalive.** A streaming chat request (all three wire formats) returns its
200 response and SSE headers as soon as the request is validated and the attempt loop
starts — before the first upstream frame — with `Content-Type: text/event-stream`,
`Cache-Control: no-cache`, `X-Accel-Buffering: no`. While a stream is open between real
frames (before the first content frame, between deltas, between tool rounds) the router
writes a keepalive every `[timeouts] keepalive_ms` (default 15000, `0` = off, otherwise
`1000..=300000`), reset after every real frame, **never** after the terminal frame:
Chat Completions `: keepalive\n\n`; Responses `event: keepalive\ndata: {"type":"keepalive"}\n\n`;
Anthropic Messages `event: ping\ndata: {"type":"ping"}\n\n`. Keepalives are wire bytes,
not content: they do not set the content commit point (failover stays possible before the
first real frame), do not reset `first_event_ms` / `idle_ms`, carry no tokens and no
attempt row. Two booleans: `headers_sent` (wire commit) and `content_committed` (failover
boundary). A pre-content failure after headers went out is an in-protocol SSE error frame
on HTTP 200 (no `[DONE]` after an error); before headers it stays HTTP 504 as today.
**Timeouts.** `[timeouts]` (ms unless `_s`, `0` = disabled, negative rejected, above 30
days `2_592_000_000` ms / `2_592_000` s rejected): `keepalive_ms = 15000`,
`first_event_ms = 2700000`, `idle_ms = 2700000`, **new** `nonstream_ms = 1200000`,
`total_ms = 0` (was 600000), `tool_run_ms = 60000`, `media_ms = 300000`,
`decision_ms = 30000`, `audio_ms = 300000`, `embedding_ms = 30000`,
`realtime_idle_s = 300`, `realtime_max_s = 3600`, `describe_ms = 5000`,
`install_ms = 30000`, `sync_ms = 180000`, **new** `connect_ms = 10000` (replaces the
hard-coded 10 s host `http-fetch` connect timeout), **new** `allow_request_override =
false`. Semantics: `first_event_ms` (streaming attempt) and `nonstream_ms` (whole attempt
for `stream=false`, all three formats) run from invoke start to the first **content/state**
frame — upstream pings, comments and empty deltas do not satisfy them; `idle_ms` runs
after content commit and is reset only by content/state frames; `total_ms > 0` caps the
whole logical request (all rounds, attempts, pool wait, tool time); `connect_ms` bounds
the host HTTP connect; `decision_ms` / `embedding_ms` / `audio_ms` / `tool_run_ms` /
`media_ms` / `realtime_*` unchanged in scope. Per-entry override: an optional
`timeout_ms: u64` on descriptor `model` and entry `manifest` (the WIT records `model` and
`manifest` gain `timeout-ms: option<u64>`); absent → the surface's global key; `> 0` →
attempt deadline for that entry (capped by `total_ms` when set and by 30 days; a wasm
module cannot raise a deadline above the config clamp); `0` → no deadline for that entry
(e.g. a 7-day batch `timeout_ms = 604_800_000`, a 24 h render `86_400_000`). Per-request
override only when `allow_request_override = true`: `x-atomic-router-timeout-ms` (caps
`total_ms`), `x-atomic-router-first-event-ms`, `x-atomic-router-idle-ms`,
`x-atomic-router-keepalive-ms`, each clamped to 30 days and to its config maximum;
ignored when off. `details.deadline` vocabulary: `first_event_ms`, `nonstream_ms`,
`idle_ms`, `total_ms`, `tool_run_ms`, `media_ms`, `decision_ms`, `audio_ms`,
`embedding_ms`, `realtime_idle_s`, `realtime_max_s`; Anthropic 504 maps to
`timeout_error`. **Contract rule (0.2.0 stays).** The descriptor fields are additive
optionals, so the contract string and the `describe().contract` predicate stay
`atomic-router:provider@0.2.0`; the host's WIT is the authoritative layout. Component-model
records are positional, so a module built against the pre-D248 WIT does not type-check
against a 0.4.0 host and is recorded `incompatible`; the v0.4.0 release rebuilds all eight
shipped providers from the new WIT and the updater reinstalls default plugins from the new
tag (D247). Third-party providers rebuild against the 0.4.0 `wit/provider.wit`. A bump to
0.3.0 is deferred to the next interface change that is not additive.

**Why.** The router sent no bytes before the first upstream event (`ChatSession::start()`
drove until the first frame, then built the response), and `first_event_ms = 30 s`,
`idle_ms = 60 s`, `total_ms = 600 s` contradicted the requirement (15-min non-streaming
work, chunks up to 45 min into a stream, tool calls lasting days). Every hop under a
45-minute silence has an idle timeout far below it: nginx `proxy_read_timeout` 60 s, AWS
ALB 60 s, Cloudflare 125 s (524), Node undici `headersTimeout`/`bodyTimeout` 300 s,
Anthropic SDK streaming idle 300 s, Codex stream idle 300 s, Claude Code watchdog 300 s;
Switchyard 0.5.0's server never emits keepalives and drops upstream comment frames, so
only the router can keep the connection alive. Keepalives must be valid for each parser:
OpenAI comments are ignored by every compliant parser but do not satisfy application-level
timers (Codex), Anthropic documents `event: ping`, Responses has OpenAI's own
`{"type":"keepalive"}` event (every 30 s since 2026-02); 15 s is a 4× margin under the
60 s proxy defaults and matches axum's `KeepAlive` default and LiteLLM's example (LiteLLM
clamps 1–300 s). `total_ms` as a 10-minute request cap has to be opt-in because a tool
call may legitimately run for days; a per-entry `timeout_ms` belongs with the thing that
knows how long the call takes. Research: `r2-streaming-timeouts` (R1–R4).

**Cost.** Keepalives keep a failing connection open until `first_event_ms` / `idle_ms`
(45 min) unless `total_ms` is set; `total_ms = 0` removes the default whole-request cap
(watchdog is `idle_ms` + `nonstream_ms`); every existing test that relied on 30 s / 60 s
/ 10 min defaults pins `[timeouts]`; `keepalive` events are unknown to strict typed
clients (a config `comment` fallback is a possible follow-up); the WIT record change
re-builds all guest plug-ins and makes pre-0.4.0 wasms `incompatible` until reinstalled;
client-side timers (SDK 600 s default, undici 300 s, Claude Code watchdog) cannot be fixed
by the router and are documented in `docs/usage.md`.

**Refs.** `spec/data-shapes.md` §2 (timeouts, validation, scope table, keepalive bytes),
§4 (`details.deadline`); `spec/provider-contract.md` (optional `timeout_ms`, validation
and clamp); `wit/provider.wit` (`record model`, `record manifest`); `config/default.toml`;
`crates/config/src/schema.rs`; `crates/ingress/src/{tool_loop.rs,surfaces.rs,images.rs}`;
`crates/provider-host/src/{invoke.rs,host_api.rs,bindings.rs}`;
`crates/translation/src/errors.rs`; `docs/usage.md` "Streaming keepalive and timeouts";
research `v04/research/r2-streaming-timeouts/report.md`; D59, D82, D100, D105, D147.

**Tests.** Per-format keepalive bytes and "none after the terminal frame"; headers
immediately with a silent upstream and no `first_event_ms` expiry; keepalives during
mid-stream and tool-round silence; `idle_ms` expiry → in-protocol error, no `[DONE]`;
keepalives are not a commit (failover still happens before the first content frame; all
attempts failing after headers → 200 + error event); upstream pings/comments/empty deltas
do not reset `first_event_ms` / `idle_ms`; `keepalive_ms = 0` disables; `total_ms = 0`
means no cap; 30-day clamp and negative rejection at the config level; per-entry
`timeout_ms` (tool `604_800_000` honoured, `0` = none, clamp); per-request headers
ignored by default and applied/clamped when enabled; client abort after a keepalive → 499
and no leaked ticker; response headers `text/event-stream`, `no-cache`,
`X-Accel-Buffering: no`, no `Content-Length`; non-stream attempt completing at 15 min and
failing at `nonstream_ms` with `deadline = nonstream_ms` in all three envelopes; existing
p2/p3/p5 timeout tests updated to pin `[timeouts]`.

---

## D249 — Default plugins: only the aimlapi provider installs at boot

*2026-12-26*

**Decision.** `[plugins] default` becomes a one-entry list:
`github:aimlapi/atomic-router:v0.3.1:atomic_router_provider_aimlapi.wasm` (the tag moves
to `v0.4.0` at the release step like every other default id). `PluginsConfig::default()`
and `config/default.toml` both carry that single id. The other seven shipped providers
(`openrouter`, `fal`, `monid`, `hirebase`, `atomic-mail`, `jev`, `jobs`) are still built
and uploaded as release assets and remain installable by GitHub id with
`admin_plugins_install` / the admin UI / the CLI config — they are simply not installed
on first boot. Existing installs keep whatever their written `config.toml` lists.

**Why.** Installing all eight at boot made the first start slow and noisy: every plugin
is fetched from GitHub, described, its keyless dynamic catalog (openrouter 532 models,
fal ~1,500 endpoints, monid 5,202 endpoints) is listed and offered to the chat `tools`
merge, and the Overview page shows seven providers that need keys before the user can
call anything. The aimlapi provider is the house provider (chat, embeddings, decisions,
audio, realtime, eight opaque entries) and is the one a new user is asked to key first.
One default plugin keeps the first boot bounded and the catalog small; the rest are a
deliberate choice.

**Cost.** A user who wants OpenRouter/fal/… must install the plugin (one admin op or one
UI click). Docs, specs, tests and the bundled skills that said "eight default plugins" /
"eight shipped" were corrected in the same change (`docs/plugins.md`,
`docs/usage.md`, `docs/architecture.md`, `spec/data-shapes.md`, `skills/**`); the release
still ships all eight assets.

**Refs.** `config/default.toml`; `crates/config/src/schema.rs` (`PluginsConfig`);
`docs/plugins.md`; `spec/data-shapes.md` §2, §9; `skills/atomic-router/SKILL.md`;
`skills/atomic-router-plugins/SKILL.md`; `crates/atomic-router/tests/p13_distribution.rs`
(release-tag consistency).

**Tests.** `crates/config`: `default_plugin_list_is_only_the_aimlapi_plugin` (the
embedded TOML and `PluginsConfig::default()` equal the one-entry list);
`p13_release_version_consistency` asserts one default id and that it uses the release
tag; boot-default tests install from explicit id lists and are unaffected.

---

## D250 — Anonymous usage telemetry: vendor-neutral exporter, PostHog EU capture v1 default, opt-out with first-run notice, no secrets

*2026-12-26*

**Decision.** One anonymous snapshot per install per 24 h, `event =
"atomic_router.daily"`, schema `atomic_router.usage/1`, built as a vendor-neutral
serializer in a new host crate `atomic-router-telemetry-report` (package
`atomic-router-telemetry-report`). The snapshot is allowlist-only: `schema`, `$lib`,
`$lib_version`, `version`, `os`, `os_major`, `arch`, `run_mode`
(`service|foreground|cli`), `ci`, `install_age_days`, `window_h`, `uptime_h`, `requests`,
`requests_ok`, `requests_error`, `requests_by_kind`, `errors_by_code` (top 8 then
`other`), `attempts`, `plugins_installed`, `plugins_used`, `providers_configured`,
`surfaces`, `features` (booleans + `skills` count), `records`; zero counters are omitted;
no prompt, key, model name, plugin slug, endpoint path or user identifier is ever sent;
wire payload hard-capped at 2 KiB (lowest-priority buckets dropped in a fixed order).
Wire formats (`[telemetry] format`): `posthog-v1` (default — `POST
https://eu.i.posthog.com/i/v1/analytics/events`, `Authorization: Bearer <public token>`,
`{"created_at": …, "batch": [{"event", "uuid", "distinct_id", "timestamp",
"options": {"process_person_profile": false}, "properties"}]}`, `PostHog-Sdk-Info`,
`PostHog-Request-Id`, `PostHog-Attempt`, `PostHog-Request-Timestamp` headers),
`posthog-legacy` (`/batch/`, for self-hosted PostHog older than 2026-10-21), `otlp-json`
(OTLP `resourceLogs`/`logRecord` envelope with `signoz-ingestion-key` for a SigNoz OTLP
receiver) and `json` (the neutral envelope verbatim for a first-party collector). Config
(`[telemetry]`, extended): `retention_days = 30` (raw records, unchanged), `enabled =
true`, `endpoint = "https://eu.i.posthog.com/i/v1/analytics/events"`, `key = ""` (public
write-only `phc_…` token; empty = inactive, nothing sent, `TelemetryInfo.configured =
false`), `format = "posthog-v1"`, `interval_s = 86400` (`0` = disabled; a non-zero value
below 3600 is honoured as 3600), `timeout_s = 10`, `analytics_retention_days = 400`
(D251). Env overrides: `ATOMIC_ROUTER_TELEMETRY_ENDPOINT`, `ATOMIC_ROUTER_TELEMETRY_KEY`,
`ATOMIC_ROUTER_TELEMETRY_FORMAT`; kill switches `DO_NOT_TRACK=1`,
`ATOMIC_ROUTER_NO_TELEMETRY=1` and `enabled = false`. State: `<managed_dir>/telemetry.json`
(0600) `{schema, install_id (UUIDv4), created_at, notice_shown, last_attempt_at,
last_ok_at, last_status, pending}`; a pending snapshot is kept at most 7 days. Schedule:
own tokio task, first snapshot 5 min after boot when the install is older than 24 h (or
first run), then every `interval_s` ± 10 %; one retry on 408/429/5xx (max 2), then the
pending snapshot waits for the next day; the task never blocks boot or requests. First-run
notice (stderr at first boot, `install.sh`, one-time Admin UI card, `docs/privacy.md`)
names the one-command opt-out, `DO_NOT_TRACK` and the docs URL before the first send.
CLI: `atomic-router telemetry status|preview|send [--dry-run]|off|on|rotate-id|reset`
(`off`/`on` rewrite only `[telemetry] enabled` in the config file, preserving other keys
and comments). Admin ops 25–27: `admin_telemetry_info` (`GET /telemetry`),
`admin_telemetry_send` (`POST /telemetry/send`, body `{dry_run?: bool}` →
`{sent, status, preview?}`), `admin_telemetry_rotate_id` (`POST /telemetry/rotate_id`).
Admin UI: a Telemetry card on Settings (toggle, install id, preview payload, send test).
We have no PostHog project yet: `key` is empty today, so the shipped default sends
nothing until ops creates the EU project and sets the public `phc_…` token in
`config/default.toml` (or the release build). The pipeline is fully testable with `key`
set and `endpoint` pointed at a local mock server, and through `telemetry send --dry-run`.

**Why.** Maintainers need to know whether installs are alive and which version / OS /
surface is used, without touching user content. SigNoz at `signoz.aimlapi.com` is behind
Cloudflare Access (every path except `/mcp` answers 302 to `cloudflareaccess.com`) and
the Community edition has no ingestion keys, so it cannot take a public write-only key
today; PostHog EU Cloud capture v1 is ready now: the project token `phc_…` is designed to
be public (POST-only, write-only), the EU ingest host is `eu.i.posthog.com` (Frankfurt,
DPA, 12-month retention, IP discard), the free tier is 1M events/month (≈ 33k daily-active
installs at one event per day), and ingestion is plain HTTPS JSON. Keeping the payload
neutral and the wire a serializer lets the project switch to its own SigNoz OTLP endpoint
or any collector by config, without a release. Opt-out (not opt-in) matches Ollama, Go,
VS Code, Zed and `DO_NOT_TRACK`; the first-run notice before the first send and the
`preview` CLI keep it honest. Research: `r3-telemetry` (§0–§10).

**Cost.** A small, permanent network egress once a day (one HTTPS POST, ≤ 2 KiB) and an
opt-out default users must trust; PostHog becomes a data processor (EU region, no PII);
the token is not available yet (a release-config step); four serializers to keep tested.

**Refs.** `spec/data-shapes.md` §2 `[telemetry]`, §6 telemetry ops, §7 (payload schema,
wire formats); `docs/privacy.md`; `crates/telemetry-report/`;
`crates/atomic-router/src/main.rs` (CLI); `crates/config/src/schema.rs`;
`docs/usage.md` "Telemetry"; `docs/self-hosting.md`; research
`v04/research/r3-telemetry/report.md`.

**Tests.** Serializer unit tests: allowlist (unknown fields dropped), 2 KiB cap and
drop order, zero-counter omission, schema version constant, each of the four wire
formats as golden JSON (PostHog v1 headers + body, legacy `/batch/`, OTLP `resourceLogs`,
neutral). State tests: install id created once with 0600, pending expiry at 7 days,
rotate-id yields a new id. Scheduler tests with paused time: first snapshot after 5 min
only when install age > 24 h; interval honoured (`0` = off); `DO_NOT_TRACK=1`,
`ATOMIC_ROUTER_NO_TELEMETRY=1` and `enabled = false` produce zero HTTP requests; empty
`key` → `configured: false` and no request; env overrides win over the file. Integration
against a local mock HTTP server: 200 sent and `last_ok_at` set, 400 dropped, 429/500
retried and kept pending, timeout 10 s. Admin/MCP parity for the three ops and
`telemetry send --dry-run` prints the exact bytes without sending.

---

## D251 — User usage analytics: SQLite-native hourly rollups, covering indexes, structured query op (REST + MCP + CSV), read-only reader, retention, percentiles

*2026-12-26*

**Decision.** Analytics is computed inside the existing SQLite database (no DuckDB,
DataFusion or external service). Migration `0005_analytics.sql` adds two hourly rollup
tables `analytics_requests_hourly` and `analytics_attempts_hourly` (`WITHOUT ROWID,
STRICT`; hour key `YYYY-MM-DDTHH:00Z`; dims `model|kind|wire_format|status|error_code`
and `kind|plugin_id|provider_model|entry|status|error_code|request_kind`; sums of
requests, errors, tokens, `cost_nanos` (integer nano-USD = `ROUND(cost_usd * 1e9)`),
latency sum/max, attempts, tool rounds) plus the raw covering indexes
`requests_analytics_model(model, started_at, status, kind, cost_usd, tokens_in,
tokens_out, cached_tokens_in)` (replacing `requests_model`) and
`request_attempts_analytics_provider(kind, plugin_id, started_at, provider_model, entry,
cost_usd, tokens_in, tokens_out, cached_tokens_in, status, request_id)`, and backfills
the rollups from existing rows in the same migration. The rollups are upserted inside the
same transaction as the request/attempt insert (one upsert per distinct dimension
combination; `latency_ms_max = MAX(...)`, `requests` counted once per distinct
`(hour, dims)` per request on the attempts rollup). Raw retention (`[telemetry]
retention_days = 30`) is unchanged and does not cascade to the rollups; they are pruned
by `[telemetry] analytics_retention_days = 400` (`0` = keep forever), independently.
Analytics reads run on a dedicated **read-only WAL reader connection**
(`Connection::open_with_flags(SQLITE_OPEN_READ_ONLY)`, `PRAGMA query_only=ON`,
`busy_timeout`) behind its own mutex, never the single writer; a progress handler aborts
a query at 3 s → `timeout`. One admin op, the 28th: REST `GET /api/v1/admin/analytics`
(query args; `?format=csv` or `Accept: text/csv` → RFC 4180 CSV attachment
`analytics.csv`, capped 50,000 rows) and MCP `admin_analytics_query` — one structured
query builder from whitelisted args, no raw SQL: `source` (`requests`|`attempts`),
`range` (`24h|7d|30d|90d|all`, default 30d), `from`/`to` (RFC 3339 or unix ms, half-open
`[from, to)`, UTC), `bucket` (`none|hour|day|week|month`), `group_by` (comma-separated,
≤ 2 dims: requests `model,kind,status,wire_format,error_code`; attempts
`plugin_id,provider_model,entry,kind,status,error_code,request_kind`), `order_by` (a
metric name; default `bucket_start asc` with a bucket, else `cost_usd desc`), `order`,
`limit` 1..=500 (default 100), `percentiles` (`p50,p95,p99`, opt-in), and equality /
comma-list filters `model, kind, request_kind, status, wire_format, error_code,
plugin_id, provider_model, entry`. Response (flat rows, canonical metric set always
returned): `{source, from, to, from_ms, to_ms, bucket, group_by, currency: "USD",
totals{requests, errors, error_rate, tokens_in, tokens_out, cached_tokens_in, cost_usd,
latency_ms_avg, latency_ms_max}, rows[…same metrics + bucket_start + dims…], row_count,
truncated, generated_at}`; `totals` is always over the whole filtered range independent
of `limit`; `error_rate = errors / requests` (6 dp); `cost_usd = sum(cost_nanos)/1e9`
(9 dp). `source = attempts` adds `attempts` and `requests = COUNT(DISTINCT request_id)`.
Attribution: requests from `requests` (one row per client operation, `cost_usd` = sum of
its attempts), provider/tool from `request_attempts` (`plugin_id`, `provider_model`,
`entry`); the two are never summed into one total (`Σ requests.cost_usd == Σ
attempts.cost_usd`). Percentiles are opt-in and run on the raw `requests` table via
SQLite's `percentile(latency_ms, P)` with `LIBSQLITE3_FLAGS=-DSQLITE_ENABLE_PERCENTILE`
(compile flag only, no new crate); the fallback is a per-connection Rust aggregate, not a
window-function query. Admin UI `/analytics`: KPI cards, hand-rolled Solid SVG charts
(`--chart-1..6`), breakdown tabs (model, provider, provider model, tool/media, kind),
filters, CSV link — composed only from the ported UI kit (D252).

**Why.** The data is already in SQLite (`requests`, `request_attempts`), and the volume
is one developer's machine. Measured on a synthetic 1M-request / 1.5M-attempt database:
rollup queries 0.02–0.17 ms; raw covering-index `GROUP BY model` 49 ms (was 869 ms
without `ANALYZE` + index); provider grouping 69 ms vs 692 ms table scan; `percentile()`
p95 over 1M rows 0.87 s (window-function equivalent 2.4 s); DuckDB would add 29–52 MB of
static libraries plus 10–18 MB for `sqlite_scanner` and buys nothing at this scale.
Ingest-time upserts are exact by construction (no watermark, no drift, ≈ 50 µs per
request) and the 30-day raw retention no longer bounds history: 400-day hourly rollups
keep spend visible after raw rows are pruned. Summing `REAL` cost drifts
(4301.99999999991 in the benchmark), so the rollups store nano-USD integers; a separate
read-only connection keeps a 1-second scan off the writer's `Mutex<Connection>`.
Research: `r4-user-analytics` (§3–§6).

**Cost.** Two wide covering indexes added ≈ 142 MB at 1M/1.5M rows; percentiles and
sub-hour detail are limited to the raw window (30 days); distinct `requests` for the
`attempts` source aggregated from hourly rows can over-count a request whose attempts
span two hours (documented); one extra SQLite compile flag; migration 0005 backfill runs
once (≈ 2 s at 1M rows).

**Refs.** `spec/data-shapes.md` §1 (DDL 0005, rollups), §6 (op 28, args, response, CSV,
errors), §9; `crates/store/migrations/0005_analytics.sql`; `crates/store/src/analytics.rs`;
`crates/control/src/analytics.rs`; `docs/usage.md` "Usage analytics"; research
`v04/research/r4-user-analytics/report.md`.

**Tests.** Rollup correctness against raw aggregates (seeded random requests with
failover/tool attempts, every dimension, hour/day/week/month buckets); invariants
(`Σ requests.cost_usd == Σ attempts.cost_usd`, sum of rows == totals when not truncated,
attempts `requests` ≤ requests); migration backfill equals raw aggregates and prune
keeps rollups / deletes by the rollup cutoff; query-builder unit table (unknown dim →
400 `invalid_request` `details.field = "group_by"`, third dim rejected, ISO/unix-ms
parsing, `range` shorthand, half-open bounds, UTC day edges 23:59:59.999 and 00:00,
Monday week start, every `order_by` asc/desc, limit clamp, `truncated`, totals
independent of limit/order); percentiles match a Rust nearest-rank reference and are
absent unless requested; REST↔MCP parity, 401 without token, CSV content type /
disposition / CRLF / header / `Accept: text/csv`, invalid args 400, 3 s deadline →
`timeout`; concurrency: a request insert during an analytics read commits without
`SQLITE_BUSY`; UI vitest for chart path building and table sort mapping.

---

## D252 — Admin UI rebuilt on the aimlapi UI kit (isolated `ui/src/uikit/` copy), new Analytics, Updates and Telemetry surfaces

*2026-12-26*

**Decision.** The admin SPA is rebuilt on the AI/ML API UI kit (`aimlapi-front`),
porting the kit (Vue + Tailwind v4 → Solid + Tailwind v4) into an isolated copy at
`ui/src/uikit/` (tokens + components + variants + `lib/cn.ts`). `tokens.css` is already
byte-identical to aimlapi-front's, so the visual identity comes from the kit components,
not from retuned tokens. New npm deps: `tailwind-variants@3.1.1`, `@kobalte/core`,
`@floating-ui/dom@1.7.4`; dev deps `unplugin-icons`, `@iconify-json/ph`,
`@iconify-json/lucide` (icons for the ported components). The shell is rebuilt on kit
primitives (sidebar 180 px, header `h-14` with `AppLogoMark` + "AI/ML API", 13 px
links, `ThemeToggle`) and every existing page is migrated onto kit primitives with **no
new visual components** — where the kit has no equivalent the page composes the kit's
primitives. Three new surfaces are added the same way: the **Analytics** page (KPI cards,
a hand-rolled Solid SVG stacked-bar/line chart using the `--chart-1..6` tokens, no chart
library; breakdown tables; filters persisted in the URL; CSV link — reading the op 25
JSON in D251 (D255)), the **update banner/indicator** (global banner with available /
downloading / staged "Restart & update" + Release notes / Skip this version / applying
/ error states, polled every 30 s and after actions; "Check now" + "Last checked" in
Settings — D247) and the **Telemetry card** on Settings (toggle, install id, preview
payload, send test — D250). `ui/README.md` records the kit provenance, the isolation
rule (all changes live in our copy; `uikit/` must not import pages/app) and the port
notes. The dead `ui/src/components/ui/Textarea.tsx` is deleted. `ui/dist` stays committed
and is rebuilt by `npm run build`.

**Why.** The admin UI must look like the AI/ML API product and must not grow a second
design system: the audit found the token set identical already and every existing
primitive mapping to a kit equivalent (button, input, select, card, table, badge, dialog,
dropdown, tooltip, tabs, toggle, spinner, toast, theme toggle). Translating Vue to Solid
needs the Vue-specific pieces replaced by their Solid analogues (reka-ui → `@kobalte/core`,
slots/emits → props/children, `@nuxt/icon` → `unplugin-icons`, floating-ui → `@floating-ui/dom`);
`tailwind-variants` works unchanged. Keeping the copy isolated makes it transferable back
and lets dependency-cruiser enforce the boundary (D254). Research: `r6-uikit`
(§0, §5, §8).

**Cost.** A second copy of the kit to keep in sync with aimlapi-front; a one-time Vue →
Solid port; three new runtime deps and three dev deps in `ui/`; the committed `ui/dist`
must be rebuilt in the same change; the UI tests gain kit-page assertions.

**Refs.** `ui/src/uikit/**`; `ui/src/pages/{Analytics,Settings,Layout,...}.tsx`;
`ui/package.json`; `ui/README.md`; `ui/dist/**`; `crates/atomic-router/tests/p7_admin_ui.rs`;
`spec/data-shapes.md` §6 (the JSON the new pages read); research
`v04/research/r6-uikit/report.md`.

**Tests.** `cd ui && npm run build && npm run typecheck && npm run test` (vitest: chart
path builder, format helpers, update-banner state machine, telemetry card); existing
`p7_admin_ui` bundle-content assertions updated for the rebuilt SPA (kit strings, 28
admin tools, Analytics page); visual parity checked manually against aimlapi-front.

---

## D253 — Public presentation: README rewrite, banner/social assets, design skill, repo metadata

*2026-12-26*

**Decision.** `README.md` is rewritten to ≤ 150 lines in the r5 outline: centred hero
`<picture>` (dark/light 1280×360 banner) + one-line pitch, 5–6 badges (CI, release,
Apache-2.0, Rust, downloads, Discussions), a nav line, a two-line one-liner, `## Install`
(one fenced one-liner + pointer to `docs/self-hosting.md` for the env flags),
`## 60-second quickstart` (four one-line steps), feature bullets / a short comparison
table, a "why local-first" section, an architecture line, and links to `docs/` — no
installer env vars, service internals or permission lists inline. Visual assets live
under `docs/assets/`: `banner/` holds the dark/light 1280×640 social source SVGs, the
rendered `banner-social.png` (dark, < 1 MB, the social-preview upload) and the
1280×360 `banner-readme.{dark,light}.{svg,png}` pair, with the OFL Inter fonts under
`docs/assets/fonts/` and the generator `scripts/render-banner.mjs` (`@resvg/resvg-js`
2.6.2, exact palette: bg `#0F1114`, card `#14161A`, border `#282C33`, text `#F4F6FA`,
body `#C9CFD9`, muted `#9AA1AD`, brand `#2463EB` / dark accent `#3C83F6`, light bg
`#FCFCFC`, light fg `#14181F`); an admin UI screenshot `docs/assets/admin-ui.png` is
retaken after the D252 rebuild. Repo metadata via `gh repo edit`: the 142-character
description, the final 20 topics (adding `ai-gateway`, `mcp-server`, `self-hosted`,
`developer-tools`), homepage; the social-preview upload stays a manual step (no API —
`Settings → Social preview`). The repo gains `.agents/skills/design/SKILL.md` (the
reusable design skill: README structure, banner spec, palette, asset pipeline,
checklist), symlinked at `.claude/skills/design` and listed in the `AGENTS.md` skills
table. `docs/keys-needed.md` stays the key-getting reference linked from the quickstart.

**Why.** The README was accurate but written for operators, not for someone deciding in
10 seconds whether to try it: no banner, no screenshot, badges scattered, install and
service details inline. The best OSS dev-tool READMEs lead with a visual hero, a
one-liner, a copy-paste install and a 60-second path, then link depth. The banner uses
AI/ML API's own palette and logo mark so the project reads as a sibling of aimlapi.com.
Research: `r5-readme` (§1–§5).

**Cost.** Binary PNGs committed to the repo (banner < 1 MB each, fonts ~1 MB) and a node
script to keep them reproducible; the social preview image and topics need a human /
`gh` credentials; a design skill to keep truthful when the brand changes.

**Refs.** `README.md`; `docs/assets/**`; `scripts/render-banner.mjs`;
`.agents/skills/design/SKILL.md`; `.claude/skills/design`; `AGENTS.md`;
research `v04/research/r5-readme/report.md`.

**Tests.** None automated beyond the repo's own gates: `wc -l README.md ≤ 150`, the
referenced assets exist and every PNG is < 1 MB (checked by the design skill
checklist); `scripts/render-banner.mjs` re-renders the committed PNGs byte-stable on
run; markdown links resolve.

---

## D254 — Anti-slop gates: dependency-cruiser, knip, jscpd, cargo-machete, cargo-deny; CI wiring; Dependabot policy including PR #20 and the Solid 2 note

*2026-12-26*

**Decision.** Four blocking gates in the existing CI `verify` job, all fast (≈ 6 s
total): **TS/JS** devDependencies `dependency-cruiser@17.4.3`, `knip@6.58.0`,
`jscpd@5.4.4` in `ui/package.json` with scripts `arch`, `arch:json`, `knip`, `knip:all`,
`dup`, `check:arch` and configs `ui/.dependency-cruiser.mjs` (rules: no-circular error,
not-to-unresolvable error, no-dead-modules error, lib-not-to-pages-or-app,
components-not-to-pages, `uikit` not to pages/app, pages-not-to-pages, not-to-dev-dep,
no-duplicate-dep-types warn; options: `tsPreCompilationDeps`, `doNotFollow`
node_modules, includeOnly `^src`, explicit resolver extensions — **no `tsConfig`**, since
TypeScript 7 has no compiler API — and pinned to 17.x because 18.x refuses Node 25),
`ui/knip.json` (entry `src/index.tsx`, include files/dependencies/unlisted/binaries,
exports/types advisory with a 33-item baseline, `ignoreDependencies: ["tailwindcss"]`)
and `ui/.jscpd.json` (`minTokens` 70, threshold 3 %, ignore tests, typescript/tsx/css);
one CI step `Admin UI — architecture, dead code, duplication` runs `npm run arch`,
`npm run knip`, `npm run dup`. The dependency-cruiser rules know the D252 boundary:
`ui/src/uikit/**` must not import pages or app code, and app/pages must not bypass a
`uikit` primitive where the kit has an equivalent. **Rust**: `cargo-machete` 0.10.1
(`taiki-e/install-action@cargo-machete`, `cargo machete --skip-targets`, clean baseline)
blocking in `verify`; `deny.toml` (`multiple-versions = "warn"` — 23 transitive
duplicates exist today; `wildcards = "allow"` because path deps of public crates trip
the default deny; workspace-dependencies duplicates/unused deny) with a weekly `cargo
deny check bans` job in `advisories.yml` via `taiki-e/install-action@cargo-deny` (the
licence/advisory audit stays). The crate-graph gate stays
`crates/atomic-router/tests/workspace_deps.rs` (D78; extended for the two new crates in
D247/D250). **Not gated**: `cargo-modules --acyclic` (false cycles from inherent
methods, real module cycles in ingress/provider-host/store, slow), `cargo-udeps`
(nightly only), nextest / llvm-cov / semver-checks in this wave; clippy size lints stay
advisory. **Existing violations**: fix = delete the dead
`ui/src/components/ui/Textarea.tsx`; allow = `lib/` → `components/ui/`; ignore =
`tailwindcss` in knip; the rest are advisory baselines kept in the report, not files.
**Dependabot**: PR #20 (`@solidjs/router` 0.15.4 → 0.16.3) is low risk — 0.16.3 still
peers `solid-js@^1.8.6`, a local merge built the identical bundle hash
`index-B9mAbKiD.js` — wait for green `verify` + `coverage`, squash-merge, confirm main
CI and `git status --porcelain -- ui/dist` empty. PR #3 (`solid-js` 2.0.6) and #6
(`@solidjs/router` 2.0.1) are closed as a **coordinated Solid 2 migration** and stay
ignored by Dependabot; #4 (`syn` 3.0.10) is merged. Nothing to recreate.

**Why.** TypeScript/JS code written quickly grows cycles, dead exports and copy-paste;
knip, dependency-cruiser and jscpd catch all three in ~5 s and fit Vite 8 / Solid 1.9 /
vitest 4. On the Rust side the crate-dependency policy is already enforced by
`workspace_deps.rs`; `cargo-machete` adds the unused-dependency check in ~1 s on stable;
`cargo-deny bans` in the weekly advisory workflow catches duplicate and wildcard
dependencies without blocking PRs on the 23 existing duplicates. Research: `r7-slop-tooling`
(§0–§5).

**Cost.** Three npm devDependencies to update; a new CI step that can fail on new
duplication; a weekly deny job; dependency-cruiser needs explicit resolver extensions
while TypeScript 7 lacks the compiler API; a Node 25 local trap pins v17.

**Refs.** `ui/package.json`; `ui/.dependency-cruiser.mjs`; `ui/knip.json`;
`ui/.jscpd.json`; `deny.toml`; `.github/workflows/{ci,advisories}.yml`;
`.github/dependabot.yml`; `crates/atomic-router/tests/workspace_deps.rs`;
`spec/implementation-plan.md` (workspace membership); research
`v04/research/r7-slop-tooling/report.md`.

**Tests.** The gates are themselves the tests: `cd ui && npm ci && npm run arch && npm
run knip && npm run dup && npm run build && npm run typecheck && npm run test`; `cargo
machete --skip-targets`; `cargo deny check bans`; `cargo test -p atomic-router --test
workspace_deps` (28 members and the extended allowlist); CI `verify` + `coverage`
green on main after PR #20.

---

## D255 — Anonymous telemetry without SigNoz or PostHog: first-party collector design, GitHub-native interim baseline; implementation deferred from v0.4.0

*2026-12-26*

**Decision.** Anonymous usage telemetry is **design-only in v0.4.0**: nothing is
implemented or wired and v0.4.0 sends **nothing** — no `crates/telemetry-report` crate, no
usage keys in `[telemetry]` (`enabled`, `endpoint`, `key`, `format`, `interval_s`,
`timeout_s`), no default endpoint, no `telemetry.json`, no background sender, no CLI
`telemetry …` subcommand, no admin ops and no Telemetry card; `config/default.toml`
`[telemetry]` keeps only `retention_days = 30` (raw records) and
`analytics_retention_days = 400` (usage rollups, D251). This supersedes the
PostHog-EU-default, wire-transport/vendor and v0.4.0-implementation parts of D250; D250's
neutral `atomic_router.usage/1` envelope, allowlist/no-PII rules, 2 KiB cap, zero-counter
omission, opt-out + first-run-notice ethics, 7-day pending/retry shape and state/CLI
design stay as the planned contract.

*Planned transport.* HTTPS `POST` JSON to a company-owned, write-only **first-party
collector**: first choice `https://api.aimlapi.com/v1/oss/telemetry` — a new route in the
existing Express backend (`api.aimlapi.com` is public, Cloudflare-fronted, no Cloudflare
Access); fallback with the same contract `https://telemetry.aimlapi.com/v1/ping` — a
Cloudflare Worker on the aimlapi.com zone writing to Workers Analytics Engine / D1 / R2.
Request headers: `Content-Type: application/json`, `User-Agent: atomic-router/<version>`,
`Authorization: Bearer <public write token>`, `X-Atomic-Router-Event-Id: <uuidv7>`
(idempotency; retries reuse it). Reply `202 Accepted`, empty body, < 50 ms; `401` wrong
token, `413` body > 8 KiB, `429` rate-limited; the client treats anything but 2xx as a
failed attempt. Server contract: Cloudflare WAF rate-limit rule on the path (e.g.
10 req/s/IP, 200 rps), closed-schema allowlist parse (unknown fields ignored, any
`schema` starting `atomic_router.usage/` accepted), Event-Id dedupe 24 h, store raw JSON
plus extracted columns in a Postgres table `oss_telemetry_events` (or NDJSON in object
storage), hash the source IP with a daily salt (or discard it), retain 400 days.
**Public write token**: `arw_<hex>`, *not a secret* — it sits in the source/binary, can
only write (the server never reads it back), is rotatable server-side (old token accepted
for a window while a new default ships in the next release), is overridable by
`[telemetry] key` / env, and is baked later via `option_env!`/config at release; today no
token exists and none is baked.

*Planned payload.* `atomic_router.usage/1` — the flat neutral document of
`research/telemetry-options/report.md` §6.3: `schema`, `event` (`atomic_router.daily`),
`snapshot_at`, `install_id` (random UUIDv4), `app_version`, `os`, `os_major`, `arch`,
`run_mode` (`service|foreground|cli`), `ci`, `install_age_days`, `window_h`, `uptime_h`,
`requests`, `requests_ok`, `requests_error`, `requests_by_kind`, `errors_by_code` (top 8
by count then `other`, closed error codes), `attempts`, `plugins_installed`,
`plugins_used`, `providers_configured`, `surfaces`, `features` (booleans + `skills`
count), `records`. Only non-zero counters; allowlist only; deterministic key order; hard
cap 2 KiB client-side (drop order: `errors_by_code` extras → `requests_by_kind` extras →
`features` → `surfaces`) and 8 KiB at the server; first snapshot `window_h` = hours since
install capped at 24, sent at least 5 min after first boot; `ci` = CI env detected;
**never** `provider_slug`, model names, plugin names/slugs, prompts/responses, keys,
paths, hostnames, usernames, emails or request ids.

*Planned scheduling and failure rules.* One snapshot per install per 24 h ± 10 % jitter,
in its own tokio task + bounded channel, never on the request path; one in-flight request;
`timeout_s = 10`; at most 2 attempts in a day (one retry after 5 s), then stop; 2xx = ok;
408/429/5xx keep the single `pending` snapshot (≤ 7 days old, newer replaces older);
other 4xx drop and record `last_status`; any 3xx (a Cloudflare Access login interstitial)
→ failure `access_interstitial` (do not follow more than once); DNS/TLS/proxy error is
silent (`debug` log only); after 5 consecutive failed days back off to at most one attempt
every 7 days; `endpoint = ""` and no baked default → inactive (no state file, no timer, no
notice); opt-out clears `pending` immediately and re-enable waits for the next window; any
response body is ignored (status only). Opt-out + notice: default on once shipped, notice
before the first send (stderr at first boot, `install.sh`, README, `docs/privacy.md`),
disabled by `DO_NOT_TRACK=1`, `ATOMIC_ROUTER_NO_TELEMETRY=1`, `[telemetry] enabled =
false`, `interval_s = 0` or `atomic-router telemetry off`. Controller: AI/ML API
(legitimate interest, product improvement only — no ads, no sale, no cross-site tracking);
the Worker is Cloudflare as processor under its DPA; privacy contact privacy@aimlapi.com.

*Zero-infra interim baseline* (needs no endpoint and no client code; ships and stays
regardless; no personal data): (1) GitHub release asset download counts per OS/arch and
version plus shields.io badges, committed as a periodic snapshot by an Actions cron via a
`telemetry/github-downloads.jsonl` file that also records the 14-day traffic API
(clones/views/referrers/paths — the API only ever shows the last 14 days, so the cron must
run at least weekly; needs push access) — measured 2026-12-26: 748 asset downloads (40
binaries, 676 wasm plugin fetches, 13 `install.sh`), 5 releases, 484 clones / 103 unique /
2 views in the window; counts are requests, not installs or people; (2)
`.github/DISCUSSION_TEMPLATE/show-and-tell.yml` "Share your setup" discussion plus a pinned
reaction poll "Which surfaces do you use?" (existing show-and-tell/polls categories), and
an optional setup issue form carrying `atomic-router diagnostics export` output; (3)
optional one-line best-effort Abacus ping in `install.sh`
(`curl -fsS -m 3 https://abacus.jasoncameron.dev/hit/aimlapi-atomic-router/install-<version>-<os>-<arch> || true`,
gated on `DO_NOT_TRACK` / `ATOMIC_ROUTER_NO_ANALYTICS`, read daily by cron into the repo)
— a third-party individual-run integer counter with no DPA, removable with one env var;
the binary's default must not depend on any counter.

*Config keys reserved for the future implementation* (absent from `config/default.toml`,
`TelemetryConfig` and validation in v0.4.0 — documented in the `spec/data-shapes.md` §2
planned subsection): `[telemetry] enabled = true`, `endpoint` (first-party
`https://api.aimlapi.com/v1/oss/telemetry`), `key` (public write token `arw_…`), `format`
(`json` default — the neutral document verbatim to the first-party collector; `otlp-json`,
`posthog-v1`, `posthog-legacy` as future serializers), `interval_s = 86400` (`0` =
disabled, minimum honoured 3600), `timeout_s = 10`; env overrides
`ATOMIC_ROUTER_TELEMETRY_ENDPOINT/KEY/FORMAT`; kill switches `DO_NOT_TRACK=1`,
`ATOMIC_ROUTER_NO_TELEMETRY=1`; state `<managed_dir>/telemetry.json` (0600) `{schema,
install_id (UUIDv4), created_at, notice_shown, last_attempt_at, last_ok_at, last_status,
pending}`; planned (not counted in the 25 implemented ops) admin ops
`admin_telemetry_info` (`GET /telemetry`), `admin_telemetry_send` (`POST /telemetry/send`),
`admin_telemetry_rotate_id` (`POST /telemetry/rotate_id`); CLI `atomic-router telemetry
status|preview|send [--dry-run]|off|on|rotate-id|reset`. *Later switch path — config only,
no code change once the neutral serializer exists:* SigNoz = Cloudflare Access Bypass
policy + WAF rate limit for `/otlp/*` on `signoz.aimlapi.com`, SigNoz gateway (Enterprise)
with an ingestion key (per-signal daily/per-second caps, 12-month expiry) →
`format = "otlp-json"`, `endpoint = "https://signoz.aimlapi.com/otlp/v1/logs"`,
`key = "<ingestion key>"`; PostHog EU = project token `phc_…`, `format = "posthog-v1"`,
`process_person_profile: false`, 12-month retention, client-IP discard.

**Why.** SigNoz at `signoz.aimlapi.com` is behind Cloudflare Access (every path except
`/mcp` answers 302) and has no public ingestion key, and there is no PostHog project or
token, so D250's defaults are unusable today. A dead client or a dependency on an
unaccounted third-party service would be less honest than shipping no telemetry: v0.4.0
sends nothing and says so, while the design is complete. The first-party collector is
company-owned (our uptime, retention and DPA), speaks the neutral wire SigNoz/PostHog
would receive, and can be deployed after the release without a client rewrite; the
GitHub-native baseline answers installs by OS/arch/version today with zero code and no
privacy question. Research: `v04/research/telemetry-options/report.md` §0, §1, §3, §6–§8.

**Cost.** No egress in v0.4.0; later a small ops task (backend route or Worker + WAF rule
+ token) and the three target serializers to build and test; `docs/privacy.md` is a
design/plan page until the client ships; the GitHub traffic API needs push access and a
14-day window; the optional Abacus counter is run by an individual, with no DPA, and can
be inflated by anyone.

**Refs.** `docs/decisions.md` D250; `docs/privacy.md`; `spec/data-shapes.md` §2 (planned
subsection), §6 (25 ops), §9; `config/default.toml`; `crates/config/src/schema.rs`;
`docs/usage.md` §16; `docs/self-hosting.md`; `docs/architecture.md`; `spec/security.md`;
`spec/implementation-plan.md`; `README.md`; `llms.txt`; `skills/**`; research
`v04/research/telemetry-options/report.md`; `plans/v04-plan.md`.

**Tests.** v0.4.0: `cargo test -p atomic-router-config` (`[telemetry]` is only
`retention_days` + `analytics_retention_days`; the six usage keys are rejected as unknown
until they are added); `cargo test -p atomic-router --test workspace_deps` (27 members,
no `telemetry-report`). When the client lands, D250's test list applies plus the
first-party wire (`json` default), `Authorization: Bearer` +
`X-Atomic-Router-Event-Id` headers, 202/401/413/429 handling, `access_interstitial` on a
3xx HTML interstitial, the 8 KiB server cap and the Abacus installer ping.

---

## D256 — v0.4.0 integration decisions: Rust `r_percentile` aggregate (no SQLite flag), `#[admin_op(status = 202)]`, MCP Option deadlines + per-entry `timeout_ms`, embedded dist file serving

*2026-12-26*

**Decision.**
- **Percentiles**: implemented as a per-connection Rust aggregate `r_percentile(value, P)`
  registered on the read-only analytics reader connection (nearest-rank
  `ceil(P/100 * N)`, clamped `1..=N`, NULLs ignored). No `.cargo/config.toml`, no
  `LIBSQLITE3_FLAGS=-DSQLITE_ENABLE_PERCENTILE`, CI needs no env line. Supersedes the
  compile-flag sentence in D251 (D251's paragraph now names `r_percentile`).
- **`#[admin_op(status = 202)]`**: the macro accepts an optional success status;
  `admin_update_apply` answers 202 per data-shapes §6 (other ops stay 200). Other
  `admin_update_*` error mapping: `conflict` 409 with `details.reason` (+ `details.path`
  when a path is involved); `ApplyError::Io` is `internal` 500; `admin_update_ignore`
  missing/bad version is 400 `invalid_request` `details.field = "version"`.
- **MCP deadlines**: `McpConfig.total_ms` is `Option<u64>` (`[timeouts] total_ms = 0` →
  `None`, no 30-day `effective_total_ms` bridge); catalog `tools/call` honours the entry's
  per-entry `timeout_ms` (override wins, `0` = none, clamped 30 days; absent falls back to
  `tool_run_ms`/`media_ms`, `0` = none) through `invoke_with_deadline`.
- **Admin UI static files**: the SPA fallback serves any committed `ui/dist` file (e.g.
  `/fonts/*` and the Inter OFL notice referenced by the embedded CSS) before falling back
  to `index.html`; unknown non-API paths still return the SPA.
- **Composition**: `ControlPluginRefresher` lives in `crates/control/src/update.rs` and
  reuses `github_fetch` + `Control::install_bytes`; `Control` holds
  `Option<Arc<UpdateService>>` (`with_update`) and `update_field()`/`update_meta()` drive
  the MCP `update` object and `_meta`. `atomic-router` and `atomic-router-control` depend
  on `atomic-router-update`. Boot order: boot guard before the DB → readiness →
  `mark_ready` → update loop → analytics rollup prune (boot + daily); update restart
  drains `drain_timeout_s`, drops `run.json`, exits 75 under a service supervisor
  (`XPC_SERVICE_NAME`, `INVOCATION_ID`, `JOURNAL_STREAM`) or `execv`s the replaced binary
  with the original argv (`argv[0]` preserved).
- **No-service defaults**: update ops on a `Control` without an `UpdateService` return the
  disabled idle `UpdateInfo`; `apply` is 409 `update_not_staged`; `ignore` validates the
  version and echoes `ignored_version`.
- **Tests**: p23_update (5), p24_analytics (2), p25_defaults_and_ops (5),
  p26_mcp_update_surface (3); `p0_boot`/`p11_dynamic_catalogs` schema assertions are 6
  (0005 analytics + 0006 timeout_ms); `p15` uses `nonstream_ms` and the D248 200 + SSE
  error frame for pre-content exhaustion; p4/p18 tool counts are 28 (1 search + 25 admin +
  2 catalog) and 25 admin tools.

**Refs.** `spec/data-shapes.md` §2/§6/§7; `crates/control/src/{update.rs,lib.rs,router.rs,connect.rs}`;
`crates/control-macros/src/lib.rs`; `crates/atomic-router/src/{lib.rs,main.rs}`;
`crates/mcp/src/{server.rs,tools.rs,lib.rs}`; `crates/admin-ui/src/lib.rs`;
`crates/atomic-router/tests/p23_update.rs`…`p26_mcp_update_surface.rs`.

---

## D257 — v0.4.0 review-wave fixes: contract 0.3.0, header clamps, update restart/verify hardening, analytics concurrency, MCP arg flexibility, UI fixes, docs/coherence sweep

*2026-12-26*

**Decision.**
- **Provider contract 0.3.0.** The `timeout-ms: option<u64>` fields added to `record
  model` and `record manifest` by D248 change the positional component-model record ABI,
  so the contract is `atomic-router:provider@0.3.0` (supersedes D248's "contract stays
  0.2.0" rule). The host instantiates only components typed by the 0.3.0 package whose
  `describe().contract` is `"atomic-router:provider@0.3.0"`; old 0.2.0 wasms are recorded
  `status = 'incompatible'` with an actionable `status_error` (rebuild/refresh the
  plugin), and v0.3.1 shipped plugins must be refreshed — `[update] update_plugins`
  reinstalls installed plugins pinned to this repo's old release tag from the new tag.
  `wit/provider.wit` carries the 0.3.0 package line; the provider-contract spec WIT block
  stays verbatim identical.
- **Per-request timeout headers.** A nonzero header value is clamped to its ceiling:
  `x-atomic-router-timeout-ms` to `min(header, total_ms)` when `total_ms > 0` (else 30
  days), `x-atomic-router-first-event-ms`/`x-atomic-router-idle-ms` to 30 days,
  `x-atomic-router-keepalive-ms` to `1000..=300000`; `0` disables that deadline for the
  request on all four headers; malformed values are ignored. `details.deadline` includes
  `analytics_query_ms` (the 3 s analytics reader deadline).
- **Update hardening.** `POST /update/apply` with `[update] enabled = false` is 409
  `conflict` `details.reason = "update_disabled"`; `POST /update/ignore {"version": null}`
  clears `ignored_version`; `release_url` is always `https://`; apply re-verifies the
  staged file's hash and `--version` before replacing the binary; restart exits 75 in the
  SIGTERM apply window under a supervisor; readiness is marked only after the servers
  serve; staging takes the state lock; the background update loop refreshes installed
  plugins from the old tag (`update_plugins`).
- **Analytics concurrency.** The analytics query runs without blocking the writer (its
  own read-only reader connection; the Tokio worker is not blocked and the reader mutex
  is not held across the query); an empty bucketless, ungrouped query returns `rows: []`;
  `source = attempts` counts `requests` as a per-group distinct count (rows/totals may
  over-count across groups).
- **MCP arg flexibility.** `admin_update_ignore` accepts `{"version": null}`; MCP tool
  arguments tolerate omitted/null optional fields (update ops, analytics query, records
  list); catalog `tools/call` honours the entry's per-entry `timeout_ms`.
- **Admin UI fixes.** The SPA fallback serves any committed `ui/dist` file (fonts, Inter
  OFL notice) before `index.html`; the Analytics page, update banner and Settings About
  card; CSV formula-injection guard covers leading whitespace; `release_url` is
  scheme-validated (`https://`); the update banner/About card show the deployed version.
- **Docs and coherence sweep.** Every owned doc/spec updated for D247–D257: telemetry §16
  keeps only the D255 truth; wire vs content commit points and keepalive in usage,
  architecture and `llm-chat-request.md`; D251 restored verbatim (append-only); migration
  0006 (D248) documented in data-shapes §1, architecture §9 and L2; sign command matches
  `.github/workflows/release.yml` (`minisign -S -s <key_file> -m SHA256SUMS -t
  "atomic-router ${TAG}" -x SHA256SUMS.minisign`, no `-E` with `-s`, key file carries
  Ed25519); stack pins (`@solidjs/router` 0.16.3, kit deps, anti-slop tooling);
  dynamic-catalog counts approximated; `admin_*` counts 25; implementation-plan counts
  and excluded-crate wording; open-questions state line and Q87 wording; ADR bounds
  D1–D257 (data-shapes D79–D257).

**Why.** The v0.4.0 review wave (coherence, docs, security, user tryouts) found
truthfulness drift and edge-case mismatches against D247–D256; the contract bump is
forced by the positional record ABI rather than an optional additive field.

**Cost.** All shipped plugins are rebuilt for 0.3.0 and pre-0.4.0 wasms are
`incompatible` until refreshed; docs/spec churn across all owned files.

**Refs.** `spec/provider-contract.md`, `spec/data-shapes.md` (§1, §2, §4, §6, §9),
`spec/security.md`, `spec/L2-components.md`, `spec/L4-tech.md`,
`spec/implementation-plan.md`, `spec/open-questions.md`, `spec/glossary.md`,
`spec/L3-flows/*`, `docs/{usage,architecture,vision}.md`; `wit/provider.wit`;
`crates/ingress/src/tool_loop.rs`; `crates/control/src/{update,analytics}.rs`;
`crates/update/src/*`; `crates/admin-ui/src/lib.rs`; `.github/workflows/release.yml`;
research `v04/research/{coherence,review-docs,review-security,review-user}/report.md`.

**Tests.** `p23_update` (5), `p24_analytics` (2), `p25_defaults_and_ops` (5),
`p26_mcp_update_surface` (3); `p0_boot`/`p11_dynamic_catalogs` schema version 6;
`p15` D248 200 + SSE error frame; p4/p18 counts 28/25; WIT diff against
`wit/provider.wit`; documentation link/anchor and stale-string greps.

---

## D258 — v0.4.0 release: version bump, contract 0.3.0 default plugin tag v0.4.0, release contents and verification

*2026-12-26*

**Decision.**
- **Version 0.4.0.** `Cargo.toml` `[workspace.package] version = "0.4.0"` (all 27 workspace
  members inherit; `Cargo.lock` refreshed), `ui/package.json` and `ui/package-lock.json`
  `0.4.0` (root package and `packages[""]`), `config/default.toml` `[plugins] default`
  `github:aimlapi/atomic-router:v0.4.0:atomic_router_provider_aimlapi.wasm`,
  `PluginsConfig::default()` and its config test, `spec/data-shapes.md` default block and
  telemetry example `app_version` `0.4.0`. Current-version test fixtures follow the tag:
  `p23_update_mark_ready_refreshes_default_plugins` (old tag `v0.3.0` → current `v0.4.0`)
  and `update_flow::mark_ready_clears_pending_and_refreshes_plugins` (staged version dir
  uses `current_version()`). Historical `v0.3.1` notes in provider-contract/usage/flow
  docs, the `v9.9.9` update fixtures, the `plugins.rs` old-tag tests and the installer
  stub fixtures stay unchanged. ADR bound headers move to D1–D258 (data-shapes
  D79–D258). `ui/dist` embeds no version string and is unchanged by the bump.
- **Contract 0.3.0.** `wit/provider.wit` and the provider host use
  `atomic-router:provider@0.3.0` (D257); the eight shipped plugins rebuild against it.
  Plugins built for `0.2.0` (the v0.3.1 assets) are `incompatible` with an actionable
  `status_error` until reinstalled or refreshed by `[update] update_plugins` from the
  `v0.4.0` release assets. The `spec/provider-contract.md` WIT block is byte-identical to
  `wit/provider.wit` (only the markdown fence differs).
- **Release contents.** The v0.4.0 wave D247–D257: signed self-update and boot guard
  (D247); keepalive, timeout model, per-request overrides and contract 0.3.0 (D248, D257);
  aimlapi-only default plugins (D249); user usage analytics rollups, query op, CSV,
  percentiles and empty-row semantics (D251, D256, D257); admin UI on the AI/ML API UI
  kit with the Analytics source switch, update banner/About card and the retaken
  admin UI screenshot (D252, D257; `docs/assets/admin-ui.png` retaken 1800×1543, 633,511 B);
  public presentation (D253); anti-slop gates (D254); integration (D256); review-wave
  fixes and docs/coherence sweep (D257). Release assets: `atomic-router-<target>.tar.gz`
  for the three targets (Linux x86_64; macOS aarch64, x86_64), `SHA256SUMS`, `SHA256SUMS.minisig`, `install.sh`, the eight
  provider wasms (0.3.0) and the bundled skills.
- **Docs/spec truth deltas.** `docs/self-hosting.md` documents that
  `POST /update/ignore {"version": null}` clears `ignored_version`; `spec/data-shapes.md`
  lists `staged_verification_failed` among update-apply 409 `details.reason`s, documents
  `StagedBinary.sha256` = extracted executable SHA-256 (`latest.sha256` stays the asset
  archive SHA-256), bounds percentiles to the last 30 days of the requested range and
  1,000,000 `ok` values per aggregate (overflow → `null`), and names the analytics
  deadline message `analytics query exceeded the 3000 ms deadline`
  (`details.deadline = "analytics_query_ms"`); `docs/usage.md` §15 matches
  (`percentiles` 30-day/1,000,000 cap, timeout 504 message and deadline); the plugin
  issue template names `atomic-router:provider@0.3.0`.
- **Release signing.** The release workflow signs `SHA256SUMS` with minisign 2.0.1 using
  the Ed25519 GitHub secret `MINISIGN_SECRET_KEY` (configured; a missing secret fails the
  step): `minisign -S -s <key_file> -m SHA256SUMS -t "atomic-router ${TAG}"
  -x SHA256SUMS.minisig` (the key file carries Ed25519, no `-E` with `-s`). The built-in
  public key verifies `SHA256SUMS.minisig` and the trusted comment binds the tag
  (D247); forks override `[update] minisign_pubkey`.
- **Telemetry.** Design-only in v0.4.0: no client, endpoint, token, `[telemetry]` usage
  keys, admin ops or `telemetry` CLI subcommand — v0.4.0 sends nothing (D255). The
  telemetry implementation (first-party collector, snapshot, opt-out, GitHub-native
  baseline) is deferred out of v0.4.0 to a later release (D255).
- **Verification summary.** `cargo fmt --check` pass; host clippy (11 excludes) and
  guest clippy (10 wasm crates) `--all-targets -- -D warnings` pass; `cargo check
  --workspace` (11 excludes) `--all-targets` pass; ten `wasm32-wasip2` release builds
  pass; eight provider `--lib` suites 46/26/28/36/29/25/20/30 = 240 passed; `cargo test
  --workspace` (11 excludes) 531 passed, 0 failed (incl. `p13_release_version_consistency`);
  `cargo test -p atomic-router-conformance` 10 passed; UI `npm ci`, `npm run build`
  (250 modules), `typecheck`, `test` (5 files, 39 passed), `arch`, `knip`, `dup`
  (11 clones, 1.11%) pass and `ui/dist` stays clean; `cargo machete --skip-target-dir`
  pass; `cargo deny --offline check bans` bans ok; banner freshness check ok; edited
  markdown links 0 bad; four bundled skills 56,347 B ≤ 65,536 B. Screenshot verified
  from a temp HOME with five seeded requests/attempts and matching hourly rollups:
  `/analytics` 7d/day/group_by=model in light theme shows KPIs 5 / 20.00% / 810 in /
  $0.003413 / 954 ms, the stacked chart, four rows and totals; Requests/Attempts
  toggles are 80 px wide and adjacent (`277+80 == 357`) with no overlap.

**Why.** Cut the v0.4.0 release from the review-wave tree: the version and default
plugin tag must match the release tag, the contract is 0.3.0, and the docs/spec must
state the exact behavior the code shipped.

**Cost.** Fresh boots fetch the `v0.4.0` aimlapi plugin; pre-0.4.0 plugins are
`incompatible` until refreshed; release signing requires the `MINISIGN_SECRET_KEY`
secret; telemetry ships later (D255).

**Refs.** `Cargo.toml`, `Cargo.lock`, `ui/package.json`, `ui/package-lock.json`,
`config/default.toml`, `crates/config/src/schema.rs`, `crates/atomic-router/tests/p23_update.rs`,
`crates/update/tests/update_flow.rs`, `spec/data-shapes.md`, `spec/provider-contract.md`,
`spec/implementation-plan.md`, `docs/{usage,self-hosting,architecture,vision}.md`,
`docs/assets/admin-ui.png`, `llms.txt`, `.github/ISSUE_TEMPLATE/plugin.yml`,
`.github/workflows/release.yml`, `wit/provider.wit`.

**Tests.** `p13_release_version_consistency`; `p23_update` (10); `update_flow` (25);
`cargo test --workspace` 531; conformance 10; UI 39; full v0.4.0 gate sequence above.
