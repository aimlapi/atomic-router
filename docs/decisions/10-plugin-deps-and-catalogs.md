# Plugin dependencies, tool naming, and dynamic catalogs

> Scope: plugin dependencies, tool naming, and dynamic catalogs — resolution, sync, merge, and caps.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D137. MCP tool and skill name resolution (short names and URIs)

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

### D138. Opaque-tool authoring example, name rule and conformance verdict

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

### D147. Provider contract 0.2.0: dynamic catalogs (`sync`, `catalog_ttl_s`), raised caps, unknown prices and the merge cap (supersedes D119)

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

### D148. Plugin dependencies: `descriptor.dependencies`, the `call-plugin` host import, resolution, attribution and the uninstall guard *(same-repo dependency tag for per-plugin tags superseded by D346)*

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

### D160. `call-plugin` host details and nested attempt attribution (Stream 3 of D148)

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

### D161. Dependency install resolution, cycle validation and boot repair (Stream 3)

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

### D162. Remove guard, admin args, conformance dependency map and fixtures (Stream 3)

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

### D218. Catalog hot path: entry-metadata cache, keyset-paged `tools/list`, single-row `get_tool`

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

---

### D219. Incremental per-plugin FTS5 maintenance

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

---

### D267. Bounded plugin caches: LRU wasm/component caches, single-flight `compile_async`, Wasmtime disk cache

*2026-12-27*

**Decision.** Replace the unbounded wasm/component maps in `provider-host` with bounded LRU
caches (count + bytes): `WasmCache` (byte cap `[limits] wasm_bytes_cache_mib`) and
`ComponentCache` (caps `component_cache_max` + `component_cache_bytes_mib`) storing
`Arc<Compiled>` (component, `InstancePre`, `type_error`, `size_bytes`, `compiled_at_ms`,
sha256). Eviction is safe without pinning because in-flight calls hold the `Arc`/cloned
`InstancePre`. `unload` removes both entries and lookups also check sha256.
`ProviderHost::compile_async(plugin_key, sha256, wasm: Arc<[u8]>)` is single-flight per
`(plugin_key, sha256)` and compiles on `spawn_blocking`; describe/install/sync/invoke use
it. Wasmtime's own on-disk cache is enabled under `<managed_dir>/cache/wasmtime` with a
soft limit (`[limits] precompiled_cache`, `precompiled_cache_mib`), keyed/versioned by
Wasmtime (no manual invalidation). `ProviderHost::cache_stats()` returns `CacheStats`;
`/metrics` exposes cache/compile/precompiled/pool gauges (no new admin op). No new
workspace dependency; `Lru` is a small `HashMap` + `BTreeMap` seq map. Keep current
`max_instances` admission semantics; pooling allocator only behind `wasm_pooling=false`
until the N=1000 benchmark (D269).

**Why.** At 1000 plugins the O(N) costs are compile/instantiate, descriptor describe and
global catalog writes; bounded caches + content-addressed disk cache + single-flight
compile bound host memory and remove duplicate cold compiles.

**Cost.** Cache misses recompile (disk cache makes it milliseconds); `size_bytes` is an
estimate when the precompiled cache is off; the cache directory is trusted serialized data
(0600 managed dir, produced only from verified modules).

**Refs.** `crates/provider-host/src/{pool,engine,lib}.rs`, `spec/data-shapes.md` §12,
`docs/self-hosting.md`, D268, D269.

**Tests.** `pool.rs` LRU unit; 32 concurrent cold compiles compile once; `p30_plugin_scale`
eviction/re-mount; `/metrics` gauges; benchmark.

---

### D268. Lazy boot: persisted descriptor snapshot, background sweep, due-time catalog sync, generation caches

*2026-12-27*

**Decision.** Add `plugins.descriptor_hash` + `plugins.descriptor_json` (migration
`0010_descriptor_snapshot.sql`) written by `apply_descriptor` (which takes the already-known
sha256 and skips `prepare`/`write_catalog` when the hash matches and the TTL is unchanged).
Boot trusts the snapshot for an active plugin whose `module.wasm` exists, stored contract
equals `CONTRACT` and sha matches (fast stat/size+mtime path): it keeps the plugin active
without calling `describe_plugin`; catalog rows rebuild from `descriptor_json` without
compiling wasm. Missing/changed snapshots are described by a background sweep with bounded
concurrency (reusing `catalog_sync_concurrency`) every `[limits] descriptor_sweep_interval_s`
(0 = off), never serial O(N). Catalog sync becomes due-time SQL
(`WHERE status='active' AND catalog_ttl_s>0 AND synced_at+catalog_ttl_s*1000<=?1 ORDER BY
synced_at LIMIT ?2` with an index) guarded by a semaphore and per-plugin locks — no global
`lifecycle` mutex across sync/describe — with ±10 % jitter; install still marks due.
Request paths: `lazy_refresh` queries `described_at` instead of listing plugins; chat tool
merge borrows `&[EntryMeta]`; `Catalog` caches `chains`, `aliases` and `public_models` by
catalog generation; `descriptor_json` queries filter by `plugin_key`; per-plugin JSON
counts use `COUNT(*)`/`GROUP BY`. A contract constant change forces one describe on boot.

**Why.** Boot with 1000 plugins was O(N) compiles and O(N²) writes; a persisted validated
descriptor is enough to serve until the sweep re-verifies; due-time sync makes an idle tick
O(1) SQL.

**Cost.** A contract bump re-describes once on boot after an upgrade; the snapshot is
trusted only for the exact contract and sha; one more migration column pair.

**Refs.** `crates/store/migrations/0010_descriptor_snapshot.sql`,
`crates/catalog/src/{refresh,snapshot,ingest}.rs`, `crates/atomic-router/src/lib.rs`,
`crates/control/src/plugins.rs`, D267.

**Tests.** `p30_plugin_scale` (64 seeded plugins boot with zero compiles from snapshot;
changed snapshot swept; due-sync bounded concurrency); new `describe` on contract change.

---

### D290. Full provider catalogs: one standardized `Model` row per upstream model per surface

*2026-12-27*

**Decision.** An aggregator plugin's dynamic catalog exposes **every** upstream model that fits
a standardized surface as its own `Model` row `(surface, declared_name)`; no curated 12-row
stand-in when a snapshot exists. The mapping per provider (measured 2026-12-27):

- **aimlapi**: 448 rows / 447 ids — `chat` 363 (best row per chat id, priority
  `chat-completions` > `messages` > `responses/submit`; translated rows are not duplicated),
  `decision` 12, `audio_tts` 24, `audio_stt` 24, `embedding` 15, `realtime` 10
  (`openai/gpt-6-luna` is both `chat` and `decision`). `batches*` (28 ids) are skipped: no
  batch surface and their chat ids already have chat rows. Aliases (704) are not rows (no
  alias field on `Model`; same price); `capabilities`/`modalities` come from the
  `?include=pricing,modalities,capabilities` response, never from description substrings:
  `streaming` ← capabilities.streaming, `tools` ← capabilities.tools, `vision` ←
  modalities.input contains `image`, `reasoning` ← capabilities.reasoning, `audio_in` ←
  modalities.input contains `audio`, `audio_out` ← modalities.output contains `audio`
  (closed set). `capabilities.structured_output`/`parallel_tool_calls`/`file_input`/
  `web_search`/`cache` have no slot in the closed capability set and are not emitted.
- **openrouter**: 625 rows — `chat` 402, `embedding` 42, `audio_tts` 56, `audio_stt` 41,
  `decision` 56, `realtime` 28. `:batch` rows (94 chat + 5 embedding + 4 STT-only) are
  skipped until a batch submit/poll flow exists (Q93); `:tee`, `:free` and `~` ids stay as
  their own rows (upstream ids, own prices); all six surfaces are translated in the plugin.
- **fal**: 0 Model rows. fal's queue API is not a standardized chat/embedding/decision/audio
  wire (even `openrouter/router/openai/v1/chat/completions` is a non-streaming queue POST);
  every model is an `Entry` (D291) with its own schema and price (Q95).
- **monid**: 9 `embedding` rows for the 3 embedding endpoints' `model` selector variants
  (`pplx-embed-*` ×6, `octen` ×3); its 3 decision, 5–6 TTS and 3 STT endpoints stay entries
  (vendor payloads, Q94). No chat/realtime endpoints exist in the monid catalog.

`declared_name` is the upstream model id verbatim (already lowercase, ≤128 chars); no
provider prefix — models are addressed by bare canonical name and routing picks the provider
(D14). Cross-surface reuse of an id is allowed (`(surface, declared_name)` is the key).
`timeout_ms` is `NULL` on model rows (host surface deadlines apply). Unknown price stays
`{"currency":"USD","rules":[]}` (D147). A `Model` row's price and capabilities come from the
catalog response, not from hard-coded baseline tables (D158/D156 amended).

**Why.** The person requirement: every LLM, realtime, decision, TTS, STT and embedding model
is its own model row with its own price and capabilities, not 12 static rows. Surface
coverage is the contract's six standardized surfaces; anything without a standard wire is an
aggregator entry.

**Cost.** aimlapi `/v1/models?include=pricing,modalities,capabilities` is 3.08 MB / 1.1 s;
openrouter adds `/models?output_modalities=all`, `/audio/speech/models`,
`/v1/models?output_modalities=transcription`, `/v1/models?output_modalities=decisions`,
`/api/alpha/realtime/models` (Bearer), `/api/alpha/3d/models` (Bearer) — 1.5 MB / ~2 s total.
Capabilities and prices of the dropped/renamed heuristics (aimlapi description substring
match, openrouter top-provider caveat) are documented per provider (D303, D305).

**Refs.** D14, D147, D158, D156, D273; `crates/provider-aimlapi/src/catalog.rs`,
`crates/provider-openrouter/src/lib.rs`, `crates/provider-monid/src/{catalog,lib}.rs`;
`spec/open-questions.md` Q93–Q95.

**Tests.** Per provider offline fixture tests assert the exact model-row counts per surface,
zero duplicate `(surface, declared_name)`, capabilities from catalog fields (aimlapi
`tools` on ≥900 chat rows, `vision` == image modality count), empty price for `-1` routers
(openrouter) and the 3 aimlapi router ids, and no alias rows; live sync test asserts the
same counts against the live catalogs and records them in the stream report.

---

### D291. Full provider catalogs: per-model media and tool `Entry` rows — naming, kind, tags, helpers, baseline

*2026-12-27*

**Decision.** Every media model and every tool becomes its own `Entry` with its own input
schema (D293) and its own price (D294), `kind` `media` or `tool`:

- **aimlapi** — 371 media entries, one per `(type, id)` row (multi-type ids produce one entry
  per type, e.g. `pixverse/swap` video + mask): image-generations 128 (incl. the 3 3D ids,
  tagged `3d`, GLB outcome), image-editing 11, video-generations 198, audio-generations
  submit 22, audio-generations preprocess 3, OCR 8, video-masks 1; plus 968 Agent Tool tool
  entries; plus the 9 generic entries unchanged (`image_generate`, `image_edit`,
  `video_generate`, `video_get`, `audio_generate`, `ocr`, `mesh_generate`, `tools_search`,
  `tools_run`) as ad-hoc/discovery/resume fallback — total 1,348 entries.
- **fal** — 1,497 per-model entries from `/v1/models`: 62 `tool` (categories `llm`, `vision`,
  `text-to-text`, `text-to-json`, `json`, `image-to-json`, `image-to-text`, `video-to-text`,
  `audio-to-text`, `unknown`; 60 s default tool deadline) and 1,435 `media` (everything else,
  incl. 51 `training` tagged `training`, 7 no-POST `realtime` tagged `realtime` + generic
  schema, 18 `openapi.error` tagged `schema_unavailable` + generic schema). The 7 curated
  generative entries (`image_generate`, `image_edit`, `video_generate`, `audio_tts`,
  `audio_stt`, `upscale`, `background_remove`) are retired — their endpoint ids become
  ordinary `fal_*` entries; keep two helpers: `fal_schema` (tool, raw Queue OpenAPI/output
  schema, calls 0) and `fal_request_get` (tool, free read of a queue request by
  `endpoint_id`+`request_id` or status/response URLs; supersedes `video_get`) — total 1,499
  entries, ≥2 helper entries always present.
- **openrouter** — 133 entries: 70 image (`or_image_*`), 37 video (`or_video_*`), 1 3D
  (`or_3d_tencent_hy-3d-3.6`), 13 rerank (`or_rerank_*`), 11 server tools (`or_tool_*`), and
  the `or_video_get` resume helper (tool, free). Image/video/3D are `media`; rerank, server
  tools and helpers are `tool`.
- **monid** — the 5,292 pinned endpoints (`monid_<provider>_<endpoint-slug>`, existing
  scheme, 0 collisions) + the 8 static control entries unchanged (`monid_discover`,
  `monid_inspect`, `monid_run`, `monid_run_get`, `monid_run_stop`, `monid_balance`,
  `monid_catalog`, `monid_whoami`) = 5,300 entries. Generators (categories
  image-generation, image-enhancement, video-generation, video-enhancement, video-editing,
  3d-generation, audio, music-generation, and the TTS/STT/speech-to-speech endpoints) are
  `kind: media` with timeout 300,000 ms; everything else is `kind: tool`.

**Naming.** Provider-prefixed, lowercase, ≤128 chars, stable across syncs, and unique by
`(kind, local_name)` **and** registered `mcp_name` (host validation catches conflicts; the
plugin must avoid them deterministically):

- aimlapi media: `aimlapi_<flow>_<slug>` with `<flow>` ∈ `image_generate`, `image_edit`,
  `video_generate`, `audio_generate`, `audio_preprocess`, `ocr`, `video_mask`;
  aimlapi tools: `aimlapi_tools_<slug>` (frozen prefix; e.g.
  `aimlapi_image_generate_flux_schnell`, `aimlapi_tools_accuweather_list_cities`).
- fal: `fal_<slug(endpoint_id)>` (frozen algorithm: `/`, `.`, `_` → `_`, verified 0
  collisions on 1,497 ids, max 66 chars; keep the full endpoint id, never strip `fal-ai/`).
- openrouter: `or_image_<slug>`, `or_video_<slug>`, `or_3d_<slug>`, `or_rerank_<slug>`,
  `or_tool_<slug>`, `or_video_get`.
- monid: `monid_<provider>_<endpoint-slug>` (frozen; existing >128-char hash suffix kept).

New slug rules (aimlapi media/openrouter): lowercase; keep `[a-z0-9.-]`; any other char
(`/`, `:`, `_`, space, …) → `_`; collapse runs of `_`; trim leading/trailing `_`; truncate so
the full name ≤ 100 chars. Preserve `.` and `-` distinctly (naive replacement collides
aimlapi ids 47 times, e.g. `gemini-3.1-flash-lite-image` vs `gemini-3-1-flash-lite-image`).
If a resulting `local_name` or its registered `mcp_name` collides with another entry in the
descriptor, append `_<sha256_hex(kind + "|" + upstream_id)[..8]>` and re-check (deterministic
hash fallback, no counters). Each provider's offline test asserts 0 collisions over the live
id set and `<name>.chars().count() <= 128`.

**Kind, tags, description.** `kind` is per the list above (host entry timeout and tool surface
follow `kind`: `tool` → `tool_run_ms` 60 s, `media` → `media_ms` 300 s, unless the entry sets
`timeout_ms`, D295). Tags: first `<provider>` (`aimlapi`/`fal`/`openrouter`/`monid`), then
`media` or `tools`, then kind (`image`/`edit`/`video`/`audio`/`ocr`/`3d`/`mask`), upstream
provider slug (≤6), capability/category, state tags (`schema_unavailable`, `realtime`,
`training`, `retiring`, `free`). Host caps: ≤16 tags per entry, each ≤64 chars. Description:
cleaned upstream description truncated to 900 chars (media) or 1,200 chars (tools) with the
pinned upstream id and price text (e.g. `(model anthropic/claude-opus-5-6; $5/M input, …)` /
`per call $0.013` / `from $0.001` / `unit price $0.000047 per result; requires max_cost_usd`
for passthrough/unit/tiered tools); no marketing boilerplate beyond the first sentence.

**Static baseline.** Static model tables and generic entries are the **no-snapshot
fallback** only: a valid v2 snapshot wins the `(surface, declared_name)` and
`(kind, local_name)` dedupe (aimlapi `merged_models` order is fixed: snapshot rows first,
baseline fills absent keys); when the snapshot is absent/v1/malformed `describe()` returns a
valid baseline descriptor (aimlapi 12 static models + 9 generic entries, openrouter 16 static
models, fal 2 helpers, monid 8 static entries, no network). The 9 aimlapi generic entries,
2 fal helpers, 8 monid control entries and `or_video_get` stay alongside per-model entries.

**Why.** The person requirement: every media model and tool is its own Tools & media entry
with its own flow and price, and every call records the specific model/entry for per-model /
per-tool analytics. Generic entries remain the fallback for ad-hoc models, discovery and
resume.

**Cost.** Large catalogs: aimlapi 1,348 entries, fal 1,499, openrouter 133, monid 5,300 —
all under `MAX_ENTRIES` 8,192; static baselines must no longer shadow live rows.

**Refs.** D30, D66, D86, D147, D158–D159; `spec/data-shapes.md` §1, §9;
`crates/provider-aimlapi/src/{lib,catalog}.rs`, `crates/provider-fal/src/lib.rs`,
`crates/provider-openrouter/src/lib.rs`, `crates/provider-monid/src/catalog.rs`.

**Tests.** Offline descriptor tests per provider: exact entry counts by kind, unique
`(kind, local_name)` and `mcp_name` across the descriptor, naming/slug collision fixtures,
generic entries present, baseline fallback valid when the snapshot is missing/v1/malformed,
snapshot rows win the merged baseline; live sync tests assert the live counts (aimlapi
371 media + 968 tools + 9 generic, fal 1,499, openrouter 133, monid 5,300).

---

### D292. Catalog snapshot schema v2: full-replacement sync, partial failure, sequential budget, v1 fallback

*2026-12-27*

**Decision.** Every dynamic plugin's `/data/catalog.json` snapshot moves to
`schema_version: 2`: it stores everything `describe()` needs to build the full descriptor
offline — `models` (declared_name, surface, capabilities, price, timeout_ms) and `entries`
(kind, name, description, `input_schema`, `output_schema`, tags, price, timeout_ms) plus the
provider-private invocation metadata (aimlapi: flow + pinned model id; fal: `endpoint_id`;
openrouter: entry kind + upstream model id; monid: provider + endpoint + method/body_type +
raw price) and `synced_at_ms`. Snapshot schema v1 (or malformed) is **invalid**: `describe()`
falls back to the static baseline (D291) and never errors; the update/resync path replaces it
with v2. `catalog_ttl_s` stays 86,400 s for all four providers. No WIT or contract change
(contract stays 0.4.0).

**Sync semantics (all four providers).** `sync()` is synchronous in the guest and fetches
**sequentially** (no host parallel fetch, no WIT change); the host budget is raised to fit
(D297): `sync_ms = 2,700,000` (45 min), `describe_ms = 30,000`, `cpu_budget_ms = 120,000`,
`memory_mib = 512`. Measured worst-case sequential times and margins: aimlapi lists 3 s +
968 tool inspects 424 s + 371 docsJson 70 s warm / 304 s cold ≈ 500–730 s (2.5–3.6× margin);
fal catalog 10 s + 150 OpenAPI pages 185 s + rate-limited pricing ≤ ~150 s ≈ 345 s (5×);
openrouter lists + 70 image endpoint fetches + 28 realtime detail fetches ≈ 17 s (100×);
monid list 160 s + 5,292 inspects at 200/min ≈ 26.5 min ≈ 29.2 min (1.54× margin). ETag/
If-None-Match reuse is not required in v0.6 (latency is per request; noted as future).

- **Order**: fetch lists → build model rows and entry skeletons → fetch per-entry schemas and
  prices → validate the built snapshot locally (counts, unique names/mcp_names, each
  `input_schema` ≤ 16 KiB, each `name` ≤ 128) → write atomically (tmp + rename).
- **Complete replacement**: a successful sync replaces the whole snapshot; removed upstream
  models/tools disappear.
- **Partial failure**: a failed primary list fetch (aimlapi models/tools lists, fal catalog
  pages, openrouter `/models` or `/embeddings/models`, monid endpoint list) returns an error
  and leaves the previous snapshot (host keeps the previous catalog, sets `sync_error`).
  Per-item failures degrade that item and the sync still succeeds: schema fetch failure →
  the provider's generic object schema + tag `schema_unavailable`; price fetch failure →
  keep the previous snapshot's price for that id if present, else `rules: []`; openrouter
  alpha/auth-gated lists (`/api/v1/tools`, `/api/alpha/realtime/models`, `/api/alpha/3d/models`)
  missing/failing → that surface/entry set is omitted for this sync (retried next TTL).
  monid: an inspect failure keeps the cached schema if present, else generic composite
  schema + tag `schema_unavailable` (do not fail the sync).
- **monid incremental schema cache**: the snapshot persists `schema_cache` keyed
  `provider + endpoint`; a sync re-inspects only endpoints whose cache is missing or whose
  list item fingerprint (`displayName`, `price`, `tags`, `categories` hash) changed, plus a
  bounded refresh of ≤200 existing cached endpoints per sync. First sync hydrates all 5,292
  schemas inside the 45-min budget; steady-state sync is the list (~160 s) plus a few dozen
  inspects.
- **No `USD`/price invention**: unknown stays `rules: []`.
- **Describe**: parse the snapshot once and move owned strings into the descriptor (no
  double tree/copies); 512 MiB guest memory covers a 16 MiB descriptor + serde tree.

**Why.** v1 snapshots had no media entries, no per-entry schema, no entries' invocation
metadata and no monid schema cache; v2 is the minimum to make `describe()` a pure read of the
snapshot. A single long sync with adequate budget is preferred over staged hydration: the
first catalog is complete immediately (monid's 45-min worst case is the accepted cost).

**Cost.** `sync()` can hold a pooled instance up to 45 min (pool 64, sync concurrency 4);
first monid sync is slow; WAL/ingest fixed in D298.

**Refs.** D147, D155, D158–D159, D268; `spec/data-shapes.md` §2, §9;
`crates/provider-aimlapi/src/catalog.rs`, `crates/provider-fal/src/lib.rs`,
`crates/provider-openrouter/src/lib.rs`, `crates/provider-monid/src/catalog.rs`;
`crates/shared/src/validate.rs`; `crates/catalog/src/refresh.rs`.

**Tests.** Per provider: snapshot v2 round-trip; v1/malformed snapshot → baseline descriptor
(no panic); atomic write; primary-list failure keeps the previous snapshot and returns an
error; per-item schema failure yields generic schema + `schema_unavailable`; monid cache
reuses unchanged schemas and re-inspects changed ones; live sync asserts wall time under
`sync_ms`, exact counts and descriptor bytes.

---

### D293. Per-entry input schema: provider source, compaction allowlist, 16 KiB cap, fallback ladder

*2026-12-27*

**Decision.** Every per-model media entry and every per-tool entry carries its own
`manifest.input_schema` — the model's or tool's actual request schema, compacted. Sources:

| Provider | Source | Extraction |
| --- | --- | --- |
| aimlapi media | `GET https://api.aimlapi.com/docs-json?model=<id>&endpoint=<type>` per media `(type,id)` (371 docs, 1.73 MiB raw, no `$ref`) | take the single path's `post.requestBody.content["application/json"].schema`; remove `properties.model` and `"model"` from `required` recursively inside every `anyOf`/`oneOf` branch (27 router models have `model` without enum — remove by key); keep the root `anyOf` branches (they encode text-to-video vs image-to-video etc.); image-editing entries adapt file-object fields (`image`/`mask`/`markup`) to accept a URL or data-URI `string` or array of strings (D295) |
| aimlapi tools | `POST https://tools.aimlapi.com/v1/tools/inspect {"tool":"<id>"}` (Bearer; 968 × top-level `input_schema`, total 1.10 MB, free) | take `input_schema` (an object schema); add runtime controls `max_cost_usd` (number; 199 tools require it — add a default 0.25 in the schema description when the tool is `requires_max_cost`), `idempotency_key`, `wait_ms`, `store_output`, `prefer`; tools whose own properties collide with a runtime name (`input` ×4, `prefer` ×1) use the nested envelope schema `{input: {<tool schema>}, max_cost_usd?, idempotency_key?, wait_ms?, store_output?, prefer?}` (D296) |
| fal | `GET https://api.fal.ai/v1/models?limit=10&expand=openapi-3.0&cursor=…` (150 pages) | `openapi.paths["/<endpoint_id>"].post.requestBody.content["application/json"].schema`, inlining `$ref` from `components.schemas`; no POST body / `openapi.error` → provider generic object schema + tag `schema_unavailable` |
| openrouter | no per-model JSON Schema endpoint: image entries from the model's `supported_parameters`; video/3D entries from the model object's `supported_resolutions`/`supported_aspect_ratios`/`supported_durations`/`frame_images`/`generate_audio`; rerank entries fixed `{query, documents[], top_n?, return_documents?}`; server tools from `GET /api/v1/tools` `input_schema` (MCP args) ; `or_video_get` fixed `{id}` | build an object schema `{type:"object", properties:{…}, required:["prompt"]}` from the declared parameters (enums per `supported_parameters` value lists; `prompt` required for image/video/3D); server tools copy `input_schema` verbatim (compacted) + optional `model` argument (default cheap tool model) |
| monid | `POST https://api.monid.ai/v1/inspect {provider, endpoint}` (free, 200/min) | take `input` (`body`/`queryParams`/`pathParams` JSON Schemas) and wrap it with pinned `provider`/`endpoint` removed: when only one of body/queryParams/pathParams exists (126/150 sampled) flatten its properties to the top level; when 2–3 exist keep `{body?, queryParams?, pathParams?}`; always add optional controls `max_cost_usd`, `tag`, `wait_ms`; `bodyType` is always `json` |

**Compaction rules (all providers).** Applied recursively to the request/input schema:

- Allowed keywords only: `type`, `properties`, `required`, `enum`, `items`,
  `additionalProperties`, `minimum`, `maximum`, `minLength`, `maxLength`, `minItems`,
  `maxItems`, `default`, `anyOf`, `oneOf`, `allOf`, `const`, `nullable`, `format`, `pattern`,
  `description`. Drop everything else (`title`, `example`, `examples`, `$schema`, `$id`,
  `x-*`, `readOnly`, `deprecated`, `$defs`, `definitions`).
- Resolve all `$ref` first (fal); any unresolvable `$ref` or non-object root → generic
  fallback schema + tag `schema_unavailable`.
- Remove the pinned target field (`model` for aimlapi media; `tool`/`provider`/`endpoint`
  for tools; `model` for openrouter image/video; `endpoint_id` for fal) at every object level
  and from `required`.
- `description` truncated to 160 Unicode scalar values (no ellipsis).
- Per-schema byte cap: **16 KiB (16,384 bytes) of compact JSON**, matching the host validation
  cap `MAX_ENTRY_INPUT_SCHEMA_BYTES` (D297). Fallback ladder when the serialized schema
  exceeds it: (1) compact with descriptions ≤160 chars; (2) drop all `description`; (3) drop
  `default`/`format`/`pattern`/`min*`/`max*` (keep type/enum/required/items/anyOf/const);
  (4) provider generic object schema `{"type":"object","additionalProperties":true}` plus
  `description` naming the pinned id and tag `schema_unavailable`. Every provider asserts
  every emitted schema is an object and ≤16 KiB in its unit tests.
- Measured inputs: aimlapi media request schemas 1.06 MiB total (max 45,292 B raw; tight
  25 KB total), tool `input_schema` 1.10 MiB total (max 10,396 B); fal inlined inputs 4.42
  MiB (median 2,430 B, p95 8,078 B, max 35,567 B; 3.59 MiB with 160-char descriptions);
  monid compacted `input` ~1.37 KB avg (max 19,645 B), wrapped ~1.8 KB avg. With the 16 KiB
  cap the emitted totals are: aimlapi ≤ ~1.6 MiB, fal ≤ ~4.0 MiB, monid ≤ ~9–10 MiB
  (descriptor totals D293/D297), all within `MAX_DESCRIPTOR_BYTES` 64 MiB (D297).

**Why.** The schema is the entry's "flow": an agent must see the model's/tool's actual
parameters (not one generic `{properties:{}}` and a `fal_schema`/`monid_inspect` detour). The
allowlist keeps descriptions (tool-calling quality) while cutting ~70% of bytes; the host
cap bounds a single pathological schema and names the offending entry.

**Cost.** Schema material is the dominant descriptor share (monid ~10 MiB, fal ~4 MiB); a
few >16 KiB provider schemas degrade to the generic schema and `schema_unavailable` (still
listed and invocable via the pinned target). Output schemas are omitted on fal (would add
0.89 MiB) and only copied for the 5 aimlapi curated tools and openrouter server tools.

**Refs.** D66, D86, D147, D148; `spec/provider-contract.md` (descriptor validation, 16 KiB
entry schema cap); `spec/data-shapes.md` §1, §9; provider `catalog.rs`/`lib.rs`.

**Tests.** Per provider: compaction unit fixtures (pinned field removed at every level incl.
`anyOf` branches, `$ref` inlined, keywords allowlisted, description truncated at 160, caps
and each fallback step triggered by a synthetic oversized schema, every emitted schema ≤
16 KiB and an object); live sync asserts schema totals, sample spot checks (aimlapi
`web/search` tool has `query`/`max_results`/`include_domains` and no `model` property; a
video entry keeps `anyOf`), and the descriptor byte totals.
