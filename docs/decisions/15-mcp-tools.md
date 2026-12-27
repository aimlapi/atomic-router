# MCP plane, tool search, tool resolution, and opaque tools

> Scope: the MCP plane — tool search, tool resolution, opaque tool invocation, skills, and MCP protocol details.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D21. The router runs tools, and resolves tool calls itself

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

### D26. One generic opaque invoke; standardised surfaces get first-class APIs, the rest is opaque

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

### D27. The router is an MCP server: everything non-standard, the standardised models, and itself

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

### D28. MCP tool search: one `search_tool`, hybrid full-text + semantic (Vamana)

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

### D32. The MCP server is Streamable HTTP on the loopback

*2026-12-21*

**Decision.** Agents reach the MCP server over **Streamable HTTP** (JSON-RPC 2.0) on the
router's loopback port — one endpoint, any key accepted (D15), like the rest of the router
(Q49 = A). No stdio bridge in v1.

**Why.** The router is a long-lived daemon (D10) on one machine; HTTP is one URL an agent can
be pointed at, like the standardised APIs. Streamable HTTP is the current MCP transport.

**Cost.** A client that only speaks stdio needs a shim (not ours to ship yet). Tool naming
across millions of plugins is unanswered — Q53.

---

### D35. Tool resolution is always on, with a priority: client → router catalog → provider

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

### D39. MCP tool names are `<org>_<repo>__<asset>__<tool>`; one installed version per plugin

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

### D41. The router is a skill store: Agent Skills over the MCP Skills extension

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

### D47. The router bundles its own skills; the MCP `instructions` field points agents at them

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

### D61. Tool resolution: always on for chat; `ingress` owns the loop; 5 rounds; errors become tool results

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

### D64. MCP tool names: one composite rule, local plugins, 64-char normalization, router-owned names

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

### D70. Tool search in v1 is SQLite FTS5 only; semantic search, embedding index and local embedding model deferred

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

### D74. Standardized models are not exposed as MCP tools in v1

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

### D90. Tool-resolution invocation addressing: `surface = entry.kind`, `entry = manifest.name`, full opaque envelope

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

### D104. FTS5 index, `search_tool` query and skill URIs recorded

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

### D113. Skill URIs and result shapes follow rmcp 3.17 (`…/SKILL.md`, `Skill`)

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

### D204. MCP `GET /mcp` 405, `tools/list` order, protocol negotiation, `search_tool` OR/prefix ranking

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

---

### D215. MCP catalog `tools/call` enforces the `[limits] budget_usd` spend cap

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

---

### D308. MCP exposure under 5,000-entry catalogs: paginated `tools/list` unchanged, `search_tool` first-class, bounded chat merge, long-name truncation

*2026-12-27*

**Decision.** No MCP protocol or op change; the existing bounded paths carry the full
catalogs and are the recommended agent path:

- `tools/list` stays keyset-paginated at `PAGE_SIZE = 100` (`crates/mcp/src/tools.rs`),
  emitting `search_tool` + 39 admin tools + one page of catalog entries with their
  per-entry `inputSchema` (median ~2–3 KB ⇒ ~200–400 KB/page; fal 1,499 = 15 pages, monid
  5,300 = 53 pages, aimlapi 1,348 = 14 pages). Cursor is base64url of the last `mcp_name`.
- `search_tool` / `admin_tools_search` (FTS5 `entries_fts`, bm25 name/tags weighted, schema
  text 0.2×, limit 1..=50, known-price first) is the discovery path for 5k catalogs; its
  ranking now uses the corrected `sort_price` (D294: `usd` fallback, monid/aimlapi/tool
  headline prices) instead of `$0`/sentinel.
- Chat tools merge: matching over cached `EntryMeta` (no schemas), then load schemas only
  for the selected ≤ `merge_max = 32` entries (D205) — unchanged; with real tool schemas in
  the catalog the merged tool list is bounded by `merge_max` and `X-Atomic-Router-Merged-Tools`.
- Long registered names: GitHub plugin names are already `raw[..55]_hash8` truncated at 64
  chars (`naming::mcp_name`); openrouter entry names (`or_*`) may truncate there — unique by
  hash, `tools/call` resolves the registered name, short declared name, and `<short>:<local_name>`
  (D137, D201). No change.
- `admin_tools_list` paging/summary (D299) is the admin/MCP list path for 5k entries;
  `all_tools` stays test-only.
- Per-entry analytics: attempts record `entry = manifest.name`, `kind = tool|media`,
  `plugin_id` (`request_attempts` + `analytics_attempts_hourly`); because every
  model/tool/media row has a unique name, analytics roll up per model/tool (D294/D296).

**Why.** 5k entries with real schemas make unpaged lists and broad chat merge loops the
risk; the paged/keyed paths already exist and only needed correct prices/ranking and admin
paging.

**Cost.** Agents must use `search_tool` or page `tools/list` on big catalogs; `tools/list`
pages grow with real schemas (~200–400 KB).

**Refs.** D28, D47, D64, D70, D137, D204, D205, D218, D219, D294, D299;
`crates/mcp/src/{tools,server}.rs`, `crates/store/src/catalog.rs`,
`crates/translation/src/tools.rs`, `crates/ingress/src/tool_loop.rs`.

**Tests.** `mcp` paging tests at 5k seeded entries (page size 100, cursor walk covers all entries), `search_tool` returns the correct specific model/tool entry and ranks priced entries by
the new `sort_price`, chat merge cap still 32 with schema loads ≤ 32, long openrouter name
truncation + short resolution, per-entry attempts rows carry the entry name.
