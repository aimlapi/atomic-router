# Routing, aliases, pricing, and failover

> Scope: routing — aliases, model selection, pricing, catalog ordering, failover, and attempt semantics.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D18. Same-name models form a fallback chain; provider model tables; operator aliases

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

### D22. Fail over immediately; the chain is sorted by price; prices come from provider modules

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

### D53. Prices are the plugin's: it creates its model table, writes defaults to the database, the user can edit them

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

### D56. Failover: `routing` returns the ordered chain, the caller drives attempts, commit point defined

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

### D62. Pricing: rate rules over usage measures, computed by `telemetry`; `sort_price` sorts chains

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

### D72. Aliases: a single-step rename map applied before catalog lookup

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

### D91. `routing.plan(surface, model_name)`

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

### D140. Catalog tool merge modes (`[tools] merge`) and record prompt breakdown (issue #12, supersedes D88's unconditional merge)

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

### D141. Spend budget, `/v1/models` pricing and aliases, record filters/counts/CSV, multi-key semantics (issue #15)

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

### D142. EGM review fixes for D140/D141: pending-spend budget accounting, unpaginated CSV, semantic matching text, pricing tie-break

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

### D187. Aliases merge rows into the target's chain immediately (D72 clarified)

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

### D188. In-band provider stream error before commit fails over (amends D56, D81, D109)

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

### D189. Admin Aliases page clarifies fallback semantics and refreshes canonical targets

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

### D200. Alias keys allow `/`; alias-target and unknown-model errors name the fix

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

---

### D201. Provider-qualified media/tool names, priced-first ambiguity and resolvable examples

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

---

### D203. `rate_limited` + `Retry-After`, provider attribution, model-before-budget, admin/connect fixes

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

---

### D205. Tool merge: stopword/whole-word matching, default `merge_max` 32, merged-count header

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

### D294. Pricing and measures for full catalogs: `usd`-authoritative cost, Tool/Media `sort_price`, decision canonical usage

*2026-12-27*

**Decision.** Three host cost/price semantics change before per-model entries carry both a
listed price and an actual `usd`:

1. **`usd` is authoritative** (`crates/telemetry/src/cost.rs`): if the effective price has a
   `usd` rule **and** the usage block contains a `usd` measure (even `0.0`), cost = Σ over
   `usd` rules of `usage.measures.usd × rate / per`, and every non-`usd` rule is skipped.
   Otherwise the existing sum over all matching rules applies. This removes the `calls` +
   `usd` double count: an entry may carry its listed `calls` estimate (for `sort_price`/UI)
   plus `usd:1/1`, and a call bills the upstream-reported actual USD (0 for free/failed
   calls when upstream reports 0). Existing plugins that report `measures.usd` with token
   rules and no `usd` rule (openrouter) are unchanged; entries with only `calls` (no `usd`
   measure reported) keep listed-price billing.
2. **`sort_price` for Tool/Media** (`crates/shared/src/price.rs`): use the `calls` rule
   first (unchanged; a zero `calls` rule sorts 0); when no `calls` rule exists but a `usd`
   rule with `per > 0` exists, return `rate / per`; else `SORT_PRICE_NONE` (1e30). Decision
   ordering never uses the `usd` rule when a `calls` headline exists. `is_zero_price`
   unchanged: any positive-rate rule (including `usd`) is priced (D245).
3. **Decision canonical usage**: `canonical_usage(Surface::Decision)` becomes
   `{input_tokens: 1000, output_tokens: 1000, requests: 1}` so token-priced decision models
   sort by a 1k/1k-token proxy and per-request models by their request price; no estimated
   `requests` rate is added to token-priced models (it would double count with actual
   tokens).

**Measures convention (all providers).** Normalized top-level `input_tokens`,
`output_tokens`, `cached_input_tokens` for uncached/cached token counts; every other
counter goes in `usage.measures` under one shared vocabulary: `cache_write_tokens`,
`cache_write_1h_tokens`, `reasoning_tokens`, `audio_input_tokens`, `audio_output_tokens`,
`cached_audio_input_tokens`, `image_tokens`, `image_output_tokens`, `web_search`,
`requests`, `images`, `megapixels`, `seconds`, `characters`, `input_characters`, `tokens`,
`pages`, `compute_seconds`, `steps`, `calls`, `usd`; aimlapi server-tool calls use
`call_<slug(tag.name)>` (e.g. `call_code_execution`, `call_websearch_tool`,
`call_google_search`). Price-rule measures must use these exact names. **Every per-model
media/tool entry reports `calls: 1` and, when the upstream response carries it, `usd`**
(actual: aimlapi `meta.usage.usd_spent`/`cost.actual_usd`, openrouter `usage.cost`, monid
`run.cost`/`billing.reportedCost`, fal `output.usage.cost` when present); aimlapi
preprocess/video-masks have no upstream `usd` → `calls: 1` only and listed-price billing.
Tool entries report `calls: 1` + `usd` (`cost.actual_usd`/`run.cost`/`usage.cost`, 0 on
failed runs where upstream returns 0). Media unit measures are reported where known
(`images`, `megapixels`, `seconds`/`characters`/`tokens`/`pages`/`compute_seconds`).

**Price-rule mapping (per provider: listed price for sorting/UI + actual `usd`).**

- **aimlapi media**: fixed/unit catalog rows → one rule on the matching measure (`calls`
  for generation/image units, `seconds`, `megapixels`, `pages`, `tokens`) at the listed
  unit price; `variants` → the default branch (`when:{}`) when present, else the minimum
  variant; `variable` with unit prices → unit rule, else `rules: []`; plus `usd:1/1` when
  the flow returns upstream `usd`. **aimlapi tools**: `[calls, usd]` where `calls` =
  `amount_usd` (`per_call`, 761), `unit_price_usd` (`per_unit`, 103; unit name and request
  lower bound in description), `min_usd` (`tiered`, 5; "from", worst case in description),
  `0` (`passthrough`, 99; no amount, `requires_max_cost` in description); plus `usd:1/1`.
  **aimlapi chat**: `input_tokens`, `cached_input_tokens`, `output_tokens` (base band;
  thresholds/batch documented approximations) + `cache_write_tokens` (origin `cache_write`,
  64 rows) + `cache_write_1h_tokens` (origin `cache_write_1h`, 34 rows) +
  `reasoning_tokens` (phase `reasoning` when the rate differs, 5 rows) + content-specific
  input rates when the catalog has them (`audio_input_tokens` etc., 13 rows) + server-tool
  `call_<tag>` rates (84 rows). `normalize_usage` is extended to emit those counters from
  the upstream usage block (cache creation, reasoning tokens, prompt token details audio,
  server tool counts); absent upstream counts stay 0. **embedding**: unchanged
  (`input_tokens`). **decision**: `input_tokens` at the real provided token rate +
  `output_tokens` at the generated rate (0 for all 12 rows); a `requests` rule only when
  the catalog prices a request unit; `requests: 1` still reported. **tts**: `seconds` from
  the `second` unit (bytedance 0.0025/s) or provided token rate × 6 tokens/s estimate;
  add `usd:1/1`, report `seconds` (required) + `usd` from the JSON `/v1/tts`
  `meta.usage.usd_spent` when present (binary `/v1/audio/speech` has no usage →
  seconds estimate applies; `gpt-4o-mini-tts` generated-audio token component remains an
  approximation). **stt**: `seconds` from the `second` unit, else provided token rate × 6
  tokens/s, else generated token rate × 6 tokens/s; **fix the 6 empty rows** — read
  `variants` when `units[].price` is null (deepgram `nova-3`/`nova-3-general`/
  `nova-3-medical` default 7.1667e-5/s) and emit `usd:1/1` + `measures.usd` from the final
  poll's `meta.usage.usd_spent` (audio.rs:390-397). **realtime**: `seconds` from the
  `second` unit (5 exact rows, rate/per as listed); 5 token-priced rows keep the documented
  `(max input rate + max output rate) × 30 tokens/s` blend (wrong for
  `qwen3-tts-flash-realtime` by orders of magnitude — documented); x-ai `call` unit
  dropped (documented).
- **fal** (from `/v1/models/pricing`, best-effort: 429/404 keep previous/empty, sync never
  fails): `seconds`→`seconds`/1, `minutes`→`seconds`/60, `input seconds`→`seconds`/1,
  `images`→`images`/1, `megapixels`/`processed megapixels`→`megapixels`/1, `compute
  seconds`→`compute_seconds`/1, `1000 characters`/`1000 UTF-8 bytes`→`characters`/1000,
  `1000 tokens`→`tokens`/1000, `1m tokens`→`tokens`/1_000_000; fixed-bundle and opaque
  units (`generations`, `requests`, `audios`, `videos`, `video segments`, `30 frames`,
  `16 frames`, `5 seconds`, `30 seconds`, `cloned voices`, `trainings`, `train units`,
  `steps`, `10 steps`, `units`, `credits`, `"1"`, `""`) → `calls` at the listed
  `unit_price` per 1; null price/unpriced → `rules: []`. All priced entries also
  `usd:1/1`; `usd` = `output.usage.cost` when the output schema has it, else the listed
  unit × reported quantity when known, else the listed estimate; tiered prose prices are
  approximate and documented.
- **openrouter**: models get token/measure rules only (no `usd` rule; `measures.usd =
  usage.cost` recorded): `prompt`→`input_tokens`/1e6, `completion`→`output_tokens`/1e6,
  `input_cache_read`→`cached_input_tokens`/1e6, `input_cache_write`→`cache_write_tokens`/
  1e6, `input_cache_write_1h`→`cache_write_1h_tokens`/1e6, `internal_reasoning`→
  `reasoning_tokens`/1e6, `web_search`→`web_search`/1, `request`→`requests`/1,
  `image`→`images`/1, `image_token`→`image_tokens`/1e6, `image_output`→`images`/1 or
  `image_output_tokens`/1e6 from the source unit, `audio`→`audio_input_tokens`/1e6,
  `audio_output`→`audio_output_tokens`/1e6, `input_audio_cache`→
  `cached_audio_input_tokens`/1e6; STT: duration (`completion=="0"`) → `seconds` rate
  `prompt`/1, token (5) → `input_tokens`/`output_tokens` per 1e6; TTS: char `prompt` →
  `input_characters`/1 (52 rows), per-second `completion` → `seconds`/1 (2 rows), token
  prompt+completion → `input_tokens`/`output_tokens` per 1e6; realtime: per-minute/hour →
  `seconds` (rate/60, rate/3600), token → blended seconds estimate; `-1` → `rules: []`.
  Entries: image video/3D per-model price from `/v1/models/{a}/{s}/endpoints` cheapest/
  default line when expressible (`images`/`megapixels`/`image_output_tokens`/`seconds`),
  else `[calls 0, usd 1/1]`; 3D `calls` 1.4/1.3 + `usd`; rerank `request`→`calls`/1 (4) or
  `prompt`→`input_tokens`/1e6 (9) + `usd`; server tools engine rate as `calls`/`seconds`
  (web_search 0.007, web_fetch 0.001, shell/bash 0.0001) + `usd 1/1`. `overrides` (86)
  and batch prices are documented approximations; `usage.cost` is the ground truth.
- **monid**: `PER_CALL` → `calls` amount + `usd 1/1`; `PER_RESULT` → `calls` = amount +
  flatFee (min one result) + `usd 1/1`; `PER_UNIT` → `{mapped measure, amount, per}` +
  headline `calls` = amount/per + `usd 1/1` (token→`tokens`, character→`characters`,
  second→`seconds`, image→`images`, result→`results`, page→`pages`, url→`urls`,
  step→`steps`, credit→`credits`, cent→`cents`); `PER_UNIT_MATRIX` → `calls` = default
  (`when.model` variants split into rows for embedding models) else min variant, "from" in
  description + `usd 1/1`; `TIERED` → `calls` = min/default (+ per-unit rule when default
  is per-unit) + `usd 1/1`; free (amount 0) → `calls 0/1` only (cost 0). Embedding model
  rule: `input_tokens` = amount × 1000 / per (per-1000-token list price) + `usd 1/1`
  recorded. `run.cost`/`billing.reportedCost` actual is reported as `usd` exactly once by
  whichever call first observes terminal (fix `read_outcome` losing it).

**Description rule.** Non-expressible pricing details (threshold bands, batch discount,
variants/matrix "from", tiered max, per-result lower bound, `requires_max_cost`) go into the
entry/model description text; actual `usd` is authoritative wherever upstream reports it.

**Why.** With `compute_cost` additive, a nonzero `calls` rule plus a `usd` rule billed
twice; and `sort_price(Tool/Media)` only read `calls`, so usd-only pricing sorted last.
The corrections fix measured under-billing (aimlapi dropped cache_write/reasoning/server
tool rows and 6 empty STT prices, decision fixed-fee estimate, tools/media empty prices;
openrouter dropped 13 components; monid every entry sorted `$0`).

**Cost.** A few hundred extra price rules across catalogs (max 64 per row; aimlapi chat
rows ≤ 10 rules); documented approximations remain for thresholds, batch, content-specific
TTS/realtime and openrouter top-provider prices.

**Refs.** D62, D85, D86, D121, D143, D147, D156, D158, D159, D245; `crates/telemetry/src/cost.rs`,
`crates/shared/src/price.rs`, `crates/ingress/src/decision.rs`,
`crates/provider-aimlapi/src/{catalog,lib,audio,opaque}.rs`,
`crates/provider-fal/src/lib.rs`, `crates/provider-openrouter/src/lib.rs`,
`crates/provider-monid/src/{catalog,opaque}.rs`; `spec/data-shapes.md` §3.

**Tests.** `telemetry::cost` unit tests (usd rule + measure wins even when `usd: 0`;
usd rule without measure falls back to sum; calls+usd does not double count);
`shared::price` tests (Tool/Media calls first, usd fallback, sentinel; Decision canonical
usage); per provider pricing fixture tests for every mapped field and the corrected rows
(aimlapi `anthropic/claude-opus-5-6` cache_write 5/M, `deepgram/nova-3` variant seconds,
`openai/gpt-4o-mini-transcribe` token price, decision `liquid/d1.2` input_tokens 0.02/M,
`aimlapi_tools_*` calls+usd; openrouter `request`-priced lyria-4, web_search on 185 rows;
monid PER_RESULT headline and embedded usd; fal unit mapping) and live spot checks in D303–
D306.

### D336. Token-detail measures are subsets of the base token counters and are carved out price-aware

*2026-12-27*

**Decision.** The normalized usage convention is: `input_tokens` is uncached prompt input
(already excluding `cached_input_tokens` and cache writes), and detail measures are
subsets of those base counters — `audio_input_tokens` and `image_tokens` ⊂ `input_tokens`;
`reasoning_tokens`, `audio_output_tokens` and `image_output_tokens` ⊂ `output_tokens`.
`compute_cost` subtracts a subset measure's quantity from its base quantity (clamped at 0)
**only when the effective price has a rule for that subset**; when the price has no such
rule the whole base count bills at the base rate. `provider-aimlapi` `normalize_usage`
keeps its uncached/cached split, applies `cached.min(prompt)` only to OpenAI-style usage
(Anthropic-style `cache_read_input_tokens` may exceed `input_tokens`, D336 M1), and emits
`image_output_tokens` from completion/output `image_tokens` (D336 M4). The `usd`-authoritative
rule is unchanged.

**Why.** Detail tokens overlap the base prompt/completion counters, so adding both rule
families double-billed every response whose detail rate differs from the base rate (e.g.
`google/gemini-2.5-flash-image` reasoning 2.645/M vs output 4.761/M billed ~37% extra).
Clamping Anthropic cache reads to `input_tokens` under-counted cached tokens by ~99% when
cache reads exceed input tokens, and the aimlapi `image_output_tokens` rule could never
match because the measure was never emitted.

**Cross-repo follow-up (plugins repo, read-only here).** `provider-openrouter`'s
`normalize_usage` follows the same subset convention; two plugin-side gaps remain and are
recorded in the fix report: (a) `tts_response` in `provider-openrouter/src/invoke.rs`
hardcodes `input_tokens`/`output_tokens = 0` instead of parsing upstream token usage for
token-priced TTS rows (M3); (b) openrouter `input_tokens = prompt - cached` leaves
`cache_write_tokens` inside the input base (should subtract it like aimlapi), and the
relationship of `cached_audio_input_tokens` to `audio_input_tokens`/`cached_input_tokens`
needs a price-aware carve-out or removal.

**Refs.** D62, D85, D105, D294; `crates/telemetry/src/cost.rs`,
`crates/provider-aimlapi/src/lib.rs`; `spec/data-shapes.md` §3.

**Tests.** `telemetry::cost`: distinct-rate reasoning carve-out (+ text-only fallback),
audio/image input and output carve-outs, base clamp at zero; `provider-aimlapi`:
Anthropic cache read > input tokens, `image_output_tokens` from completion details.
