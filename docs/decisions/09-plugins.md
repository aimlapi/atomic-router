# Plugins: install, lifecycle, settings, sync, boot defaults

> Scope: plugins as installed units — install, lifecycle, settings, sync, boot defaults, health, and removal.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D24. Settings are declared by the module, live in SQLite, and are dynamic (hot-swappable)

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

### D29. Plugins install from git repositories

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

### D30. An opaque entry is its manifest; the MCP tool definition comes from the module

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

### D31. Plugins are GitHub release assets by id; the wasm host isolates them hard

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

### D40. Local plugins: installed from a `.wasm` file on disk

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

### D43. The boot config lists the plugins installed by default

*2026-12-21*

**Decision.** The boot settings file (D33) defines a list of plugins installed by default.
They are the plugins the router brings up with on a fresh start.

**Why.** A fresh router should come up useful without the operator installing plugins one by
one through the admin API.

**Cost.** The boot path now touches the network (GitHub release assets, D31). What happens
when one cannot be fetched is open — Q65.

---

### D48. Plugins have an install hook and a private data directory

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

### D49. Provider lists refresh on demand only

*2026-12-21*

**Decision.** A plugin's model/tool list is re-read on demand only (Q62 = B): when the plugin
is installed or reinstalled, when the admin calls a refresh, or lazily when a lookup misses.

**Why.** No timer burning CPU and network on every provider; the router only learns a list
when something needs it.

**Cost.** A provider that quietly adds a model stays invisible until a refresh or a miss.
The lazy path's exact mechanics are still open — Q70.

---

### D65. Provider-bundled skills travel in the descriptor; the router bundles two skills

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

### D66. Opaque calls: sync single-in → single-out in v1; manifest fields; no async run handle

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

### D77. Plugin lifecycle: ids, install, update, refresh (lazy and admin), boot defaults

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

### D80. Plugin identity: child rows key on `plugin_key`; settings and operator prices survive update and rollback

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

### D86. Catalog state: `described_at`, `entries.sort_price`, one `sort_price` writer, capabilities exposed, reserved names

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

### D87. Install hook sees declared defaults; operator values when they already exist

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

### D99. Plugin lifecycle: lazy refresh on a tool miss, refresh validation, update hook rollback, GitHub fetch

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

### D109. Refresh outcome, install_ms budget, record and admin semantics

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

### D184. Keyless no-op sync leaves a dynamic catalog due; `missing_settings`, catalog counts (Fix B)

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

### D185. `admin_settings_set` wakes the background sync loop; in-flight setting changes stay due (Fix B)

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

### D186. Admin UI catalog sync states, "Sync now" progress, settings-save feedback and live verification (Fix B)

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

### D216. Boot/install latency: parallel default fetch; install no longer blocks on `sync()`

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

---

### D220. Atomic `module.wasm` replacement and per-plugin lifecycle lock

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

---

### D221. In-memory wasm module cache; blocking file reads off tokio workers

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

---

### D245. v0.3.1: zero-price MCP tools bypass the budget gate, plugin remove short refs, version v0.3.1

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

### D249. Default plugins: only the aimlapi provider installs at boot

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

### D261. Plugin registries: GitHub-repo `registry.json` schema 1, default registry, trust model

*2026-12-27*

**Decision.** A plugin registry is a GitHub repository with a `registry.json` (schema 1) at
the root of its default branch. Registry identity is canonical `github:<owner>/<repo>`
(`owner`/`repo` bounded; `owner/repo`, `github:owner/repo` and
`https://github.com/owner/repo` are accepted and canonicalised); the index URL is derived as
`{github_base_url()}/<owner>/<repo>/raw/HEAD/registry.json` (never a configured URL). The
default registry is `github:aimlapi/atomic-router-plugins`, seeded as a SQLite row at boot
(`[registries] default = ["github:aimlapi/atomic-router-plugins"]`,
`sync_interval_s = 21600`); custom registries are added at runtime. Index entries carry
`id` (= `short_plugin_name` of the asset), `name`, `description`, `author`, optional
`homepage`/`category`/`tags`, `version` (release tag `vX.Y.Z`), `contract`,
`min_router_version`, `asset`, `sha256`, optional `size_bytes`, optional `dependencies`
(≤ 16, present in the index); no `versions[]` history and no `icon` in schema 1; unknown
fields ignored; `registry.schema.json` (JSON Schema 2020-12) committed in the plugins repo,
validated in Rust (≤ 256 plugins, ≤ 1 MiB). Trust v1: sha256 in the index verified against
the downloaded bytes plus GitHub owner trust — no minisign signature on the index. Sync uses
`If-None-Match`/ETag and keeps the last good index offline (`sync_error` visible); six
`admin_registries_*` ops (list/get/add/remove/sync/plugins, D266-adjacent numbering 30–35);
`registry:` install sources (D263) with `replace` migrating an old-key install while keeping
settings and operator prices; `installed_elsewhere` marks the duplicate on the Discover
panel. `ATOMIC_ROUTER_GITHUB_TOKEN` rides on both `github.com` and
`raw.githubusercontent.com` origins (private registries).

**Why.** One CDN conditional GET replaces N `api.github.com` calls (no 60/h quota);
GitHub releases + raw are the registry patterns Obsidian/Homebrew/VS Code converged on;
owner pin is the trust anchor the GitHub-id installs already use.

**Cost.** Unsigned index means a compromised registry repo can point at a different asset
(sha256 binds only index↔asset); custom registries are trusted like a tap; no rollback
metadata beyond `index_sha256`/`synced_at`.

**Refs.** `crates/control/src/registries.rs`, `crates/store/migrations/0007_registries.sql`,
`crates/shared/src/naming.rs`, `crates/config/src/schema.rs`, `docs/registry.md`,
`spec/data-shapes.md`.

**Tests.** `p27_registries` (sync/304/failure keeps cache, gates, sha/size mismatch, jobs
deps, replace, offline, registry boot default); index validation unit.

---

### D262. Plugin repository split: `aimlapi/atomic-router-plugins`, vendored SDK + WIT, drift check

*2026-12-27*

**Decision.** Create the public repository `aimlapi/atomic-router-plugins` (Apache-2.0,
`main` protected with PR + `verify`, topics set) holding the seven moved provider crates
(openrouter, fal, monid, hirebase, atomic-mail, jev, jobs) plus `atomic-mail-agentic`
(D273) = 8 crates, `crates/registry-gen`, `registry.json`, `registry.schema.json`,
`.github/workflows/{ci,release}.yml`, README/AGENTS. The provider SDK and WIT are a
**vendored copy** at the same relative layout (`sdk/` + `wit/`, `../../wit`), not a Cargo
git dependency: CI fetches `wit/provider.wit` from `aimlapi/atomic-router` at a pinned tag
and fails on diff, and a documented contract-bump procedure bumps the vendored copy, the
pinned tag, `workspace.metadata.atomic-router.contract` and `min_router_version` together.
One repo-wide SemVer tag `vX.Y.Z` per release (every entry `version` = that tag; same-repo
dependency ids resolve to the dependent's tag); release publishes assets + SHA256SUMS
first, then commits `registry.json` to `main`; per-plugin `[package.metadata.atomic-router]`
feeds `registry-gen`; `registry-gen --check` guards drift.

**Why.** Offline builds and decoupled release ordering beat a git dependency; the SDK is a
thin wit-bindgen re-export, so vendoring is small; cross-plugin dependencies stay same-tag.

**Cost.** Two places hold the WIT/SDK (guarded by drift CI); a router contract bump needs a
plugins-repo commit and release; first release waits for router v0.5.0 for conformance pin.

**Refs.** `aimlapi/atomic-router-plugins` (`Cargo.toml`, `crates/registry-gen`,
`.github/workflows/ci.yml`, `AGENTS.md`), D260, D261.

**Tests.** plugins CI: fmt, clippy, workspace tests, 8 wasm builds, schema validation,
`registry-gen --check`, conformance per wasm, WIT drift diff.

---

### D263. Plugin install source grammar: release asset URL and `file:` primary; `github:`/absolute-path aliases

*2026-12-27*

**Decision.** One source parser (`parse_source`) accepts four input spellings and one
reserved prefix: primary `https://github.com/<org>/<repo>/releases/download/<tag>/<asset>`
and `file:/abs/path.wasm` (also `file:///…`, `file://localhost/…`); aliases
`github:<org>/<repo>:<tag>:<asset>` and `/abs/path.wasm`; `registry:<plugin-id>` and
`registry:<owner>/<repo>:<plugin-id>` (D261). `/releases/latest/download/<asset>` is
accepted and pinned to the resolved tag at install. Tags are exact (no auto-rewrite; a 404
hint may say `did you mean vX?` after one latest-tag lookup). Relative `file:` paths and
`~` are rejected with a hint (service cwd is not the shell's); `file:` paths are literal
(no percent-decoding); `.wasm` and a file stem are required; non-GitHub HTTPS URLs are
rejected (download + `file:`). Canonical stored `id`/`source_ref` are unchanged
(`github:<org>/<repo>:<tag>:<asset>`, local absolute path; `plugin_key` unchanged; local
source_ref stays the absolute path), so refresh/update/boot-heal/dependency-repair and
historical `plugin_id` rows need no migration. `registry:` resolves to a derived `github:`
install id. `[plugins] default` accepts `registry:` ids, expanded before the parallel boot
fetch. `replace: Option<String>` on `admin_plugins_install` migrates an old-key install
(settings + operator prices + data moved, old row removed, atomic on success).

**Why.** Pasting the release asset link is what users do; the URL is an input spelling only
so the upgrade path and stored ids stay stable.

**Cost.** One more parser surface (with 20+ classified failures, D264); `latest` installs do
not auto-update until a tag is pinned; old-key duplicates need Replace.

**Refs.** `crates/control/src/plugins.rs`, `crates/shared/src/naming.rs`,
`docs/plugins.md` `#install-update-remove`, `spec/provider-contract.md`, D264.

**Tests.** table-driven `parse_source` unit (all accepted forms + every E-code); `p1_install`
URL/`file:` cases; `p27_registries` `replace`/`installed_elsewhere`.

---

### D265. Plugin auto-updates: registry-first candidates, compatibility gate, manual apply, SQLite state

*2026-12-27*

**Decision.** The registry index is the primary version source (one ETag/304 conditional
GET per registry per check, zero REST quota); plugins with no registry candidate fall back
to one `GET /releases/latest` per distinct `(org, repo)` per check (cached in
`plugin_source_tags`); `local:` plugins never update. A candidate is offered only when its
SemVer is greater than the installed version (strip at most one leading `v`; never
downgrade), `contract == CONTRACT` exactly, and `min_router_version <= CARGO_PKG_VERSION`;
a newer incompatible candidate is stored and shown with `compatible=false` and
`incompatibility = contract_mismatch|router_too_old`. Apply is **manual only** (no silent
auto-install): `[update] plugin_check_interval_s = 21600` (0 = manual only), first check
90 s + jitter, 0–30 min period jitter, 1 h→24 h ±10 % failure backoff (Retry-After wins).
`[update] enabled = false` is the master off switch: loop idle, check returns cached
`enabled:false` with zero network, apply/update-all → 409 `update_disabled`. State lives
in SQLite migration `0008_plugin_updates.sql` (`plugin_updates`, `plugin_update_meta`,
`plugin_source_tags`, cascade on plugin removal). Update execution fetches once, verifies
the index sha256, runs a pre-flight `describe` (incompatible → 409, old kept; never
`apply_plugin_incompatible`), then `install_bytes` on the same key (preserves settings,
operator prices, `data/`; snapshot/restore on hook failure) and clears rows for every key
whose version/source changed. Update-all is dependency-first with per-plugin outcomes and
continues past failures. Cross-key move (old repo → registry key) is a fresh registry
install with `replace` (D263), not an update.

**Why.** Plugins ship more often than the router and the check is one CDN GET; manual
apply matches Grafana/n8n/Homebrew and avoids changing settings schemas unattended; SQLite
rows cascade with plugin rows.

**Cost.** A small background loop and three tables; incompatible newer versions are visible
but not actionable until the router updates; GitHub-fallback imports rely on post-download
contract validation.

**Refs.** `crates/control/src/plugin_updates.rs`, `crates/store/migrations/0008_plugin_updates.sql`,
`crates/config/src/schema.rs`, `docs/usage.md` `#plugin-updates`, `spec/data-shapes.md`.

**Tests.** `p28_plugin_updates` (304, contract/router gates, no_update, update keeps
settings/price/data, bad contract at download, checksum mismatch, hook failure rollback,
update-all order/partial failure, concurrency, disabled, interval 0, loop jitter/backoff,
GitHub fallback dedupe, local no row); unit version/compat/topo/matching.

---

### D273. `atomic-mail-agentic` plugin and the contract 0.4.0 rebuild of all plugins

*2026-12-27*

**Decision.** Add `atomic-mail-agentic` to the plugins repository
(`crates/provider-atomic-mail-agentic`, asset
`atomic_router_provider_atomic_mail_agentic.wasm`, key `atomic-mail-agentic`): it uses the
official remote MCP `https://mcp.atomicmail.ai/mcp` with host-managed OAuth (AS
`https://auth.atomicmail.ai`, resource `https://mcp.atomicmail.ai/mcp`, scopes
`mail.read mail.send`, flow `authorization_code`), setting `oauth` of kind `oauth`
(required, value always null) and `base_url` (url, default `https://mcp.atomicmail.ai/mcp`),
host `mcp.atomicmail.ai`, `catalog_ttl_s = 86400`, skill `atomic-mail-agentic`; the guest
reads `get_setting("oauth")` and sends `Authorization: Bearer <token>` to the MCP; missing
token → `provider_error(400, "missing_setting", "oauth")`. It ships alongside the API-key
`atomic-mail` (kept for headless/CI). All 8 plugins-repo crates and the router-repo
`provider-aimlapi`, `test-plugin`, `test-dep-plugin` are rebuilt against contract 0.4.0;
v0.3.0 wasms remain installable but report `incompatible` until refreshed/reinstalled.

**Why.** The hosted MCP's OAuth path is the first-party sign-in UX and removes key
handling; the API-key plugin still covers CI and single-inbox setups.

**Cost.** A bigger plugins repo (8 crates) and an 11th guest wasm build in the plugins CI;
`[plugins] default` stays aimlapi-only so new users still configure a key first (D260).

**Refs.** `aimlapi/atomic-router-plugins/crates/provider-atomic-mail-agentic`,
`docs/plugins.md` `#oauth-settings`, `docs/keys-needed.md`, D270, D271.

**Tests.** plugin unit (descriptor carries oauth block + kind-oauth setting + base_url;
bearer from `get_setting("oauth")`; missing → `missing_setting`; mock transport sync/invoke);
`p29_oauth` integration; conformance per wasm.

---

### D344. Per-plugin release tags `<id>-v<X.Y.Z>`; router accepts prefixed version tags and resolves the latest release per asset

*2026-12-28*

**Decision.** The plugins registry moves from one repo-wide release per release train to
one release per plugin. Every provider crate in `aimlapi/atomic-router-plugins` owns its
`[package].version`; a release is the tag `<id>-v<X.Y.Z>` (e.g. `exa-v0.1.0`), builds
and uploads only `atomic_router_provider_<id>.wasm` + `SHA256SUMS`, and updates only
that entry in `registry.json`, whose `version` is the tag (`<id>-v<X.Y.Z>`; a legacy
plain `vX.Y.Z` stays valid). `registry-gen` derives each entry's `version` from the
crate version, `--plugin <id>` updates one entry (merged into the existing index),
`--tag <tag>` asserts the generated version and `--check-metadata` / `--check` compare
all entries or just the one. The release workflow triggers on tags `*-v*` (GitHub
Actions does not evaluate `paths:` on tag pushes), parses `<id>` and `X.Y.Z`, checks the
crate version, builds only that crate and commits `registry: <tag>`. The router accepts
per-plugin tags: `is_version_tag` (registry parse) accepts `<id>-vX.Y.Z` whose prefix
equals the entry id, plus legacy `vX.Y.Z`; `parse_tag_version` and
`parse_installed_version` strip the prefix; `github_latest_tag(org, repo, asset, budget)`
reads `releases.atom` once per repo per check and picks the newest tag for the asset —
its own `<id>-v…` tag, else the newest legacy `v…` tag; `plugin_source_tags` is keyed
`(org, repo, asset)` (migration 0012). `min_router_version` becomes `0.7.0`, the router
release that understands prefixed versions.

**Why.** One repo-wide tag rebuilt all eight wasms on every release (compute) and
coupled every plugin's version to the release train. Per-package prefixed tags are the
monorepo convention (release-please `<component>-vX`, cargo-smart-release / Go
`<crate>/vX`, changesets `pkg@X`); a slash-free prefix keeps
`/releases/download/<tag>/<asset>` unambiguous.

**Cost.** A router release (0.7.0) must ship before the new registry parses (0.6.0
rejects prefixed versions), and the GitHub fallback for `github:` sources now reads the
atom feed (one request per repo per check) instead of the `/releases/latest` redirect.

**Refs.** `aimlapi/atomic-router-plugins` `crates/registry-gen`, `.github/workflows/{ci,release}.yml`,
`registry.schema.json`, `RELEASING.md`; `crates/control/src/{registries,plugins,plugin_updates}.rs`,
`crates/update/src/lib.rs`, `crates/store/migrations/0012_plugin_source_tags_asset.sql`,
`crates/conformance/src/matrix.rs`, `docs/registry.md`, D261, D265, D302.

**Tests.** `update` parse tests; `control` unit (registry version prefix, atom tags /
per-asset latest selection); `p0_boot`/`p11`/`p25` user_version 12; `p12_dependencies`,
`p27_registries`, `p28_plugin_updates`; registry-gen unit tests; plugins repo
`cargo test --workspace`.

---

### D345. Exa plugin (`exa`) — six opaque search tools plus the `exa` skill

*2026-12-28*

**Decision.** Add `exa` to `aimlapi/atomic-router-plugins` (`crates/provider-exa`,
asset `atomic_router_provider_exa.wasm`, `exa-v0.1.0`): six static opaque `tool`
entries over `https://api.exa.ai` (`x-api-key`) — `exa_search` (POST /search: query,
type auto/lite/deep-lite/deep, num_results, domain/date filters, category, text /
highlights / summary options, max_age_hours, moderation, additional_queries, objective,
system_prompt), `exa_answer` (POST /answer with citations), `exa_contents` (POST
/contents for URLs or search result ids), `exa_find_similar` (POST /findSimilar),
`exa_agent_run` (POST /agent/runs, polls up to `wait_ms` 55 s) and `exa_agent_run_get`
(GET /agent/runs/{id}) — plus the `exa` skill. Settings `api_key` (secret, required)
and `base_url` (url, default `https://api.exa.ai`), host `api.exa.ai`,
`catalog_ttl_s = 0`. Responses return Exa's JSON as one text content block;
`measures.usd` is `costDollars.total` (a terminal agent run / terminal read reports
it once, a pending run reports no usd). Exa error bodies `{requestId, error, tag}` map
to `provider_error{status, tag.lowercase, error}`. Arguments are snake_case, mapped to
Exa's camelCase body; unknown arguments are rejected, and the required/typed fields
are validated before the call.

**Why.** The person asked for an Exa plugin so the agent can search; the Exa API is a
fixed protocol (no per-model catalog), so a static entry list like Hirebase's is
right. The surface mirrors Exa's hosted MCP tools (`web_search`, `web_fetch`,
`agent_run`) plus `/answer` and `/findSimilar`, and the `exa` skill tells the model
which tool to pick and what each costs.

**Cost.** Six tools add ~1 entry schema set; every `exa_*` call bills Exa per request
(recorded as `measures.usd`). The conformance kit's fake upstream gained Exa routes
(`/search`, `/answer`, `/contents`, `/findSimilar`, `/agent/runs[/{id}]`).

**Refs.** `aimlapi/atomic-router-plugins/crates/provider-exa` (`SKILL.md`, `src/lib.rs`,
`src/tools.rs`), `crates/conformance/src/matrix.rs`, `docs/keys-needed.md` (EXA_API_KEY).

**Tests.** 25 provider unit tests (descriptor, settings, request mapping, error mapping
`costDollars.total` → `measures.usd`, pending→terminal run reads); conformance kit on
the built wasm (describe/contract/descriptor/sync/install/opaque_tool_call ok).

---

### D346. Dependency tag resolution with per-plugin tags: the same-repo shortcut applies only to legacy repo-wide `vX.Y.Z` tags

*2026-12-29*

**Decision.** In `resolve_dependency_source` (`crates/control/src/plugins.rs`) a key-form
dependency `github:<org>/<repo>:<asset>` uses the dependent's own release tag only when
that tag is a legacy repo-wide `vX.Y.Z` release (starts with `v`). When the dependent is
installed from a per-plugin tag (`<id>-v<X.Y.Z>`, D344), the dependency resolves its own
tag from the repo's `releases.atom` feed (`github_latest_tag` → `latest_tag_for_asset`) —
the same path already used for another repository. This supersedes the "same repo → the
dependent's tag" parenthetical of D148 for per-plugin tags.

**Why.** Per-plugin releases (D344) carry one plugin's asset per release. Installing
`registry:jobs` (`github:aimlapi/atomic-router-plugins:jobs-v0.3.0:atomic_router_provider_jobs.wasm`)
resolved its `anyapi` / `apollo` dependencies to the dependent's tag →
`releases/download/jobs-v0.3.0/atomic_router_provider_anyapi.wasm` 404 → `install_failed`
(stage `dependency`); the dependencies only installed when fetched first by their own
`registry:anyapi` / `registry:apollo` entries. Legacy repo-wide `v0.2.0` releases carried
every asset, so the shortcut stays valid for those tags.

**Cost.** One `releases.atom` read per repo per install closure when a same-repo
dependency comes from a per-plugin tag. `docs/plugins.md`, `spec/provider-contract.md`
and Q81 wording updated to the new rule.

**Refs.** `crates/control/src/plugins.rs` (`resolve_dependency_source`),
`crates/atomic-router/tests/p12_dependencies.rs`, D148, D344.

**Tests.** `p12_dependencies::p12_install_resolution_pinned_key_latest_installed` — new
per-plugin-tag case: dependent tag `caller-v7` → the dependency installs at the feed tag
(`v1`) and the atom read is recorded; the legacy `v7` case still reuses the dependent tag.


---

### D347. A dependency's `missing_setting` names the dependency plugin in its message

*2026-12-30*

**Decision.** `map_nested_error` (`crates/provider-host/src/invoke.rs`) rewrites a nested
`provider-error` with `status 400` and `code "missing_setting"` to
`"<setting> (dependency <plugin_key>)"` before returning it to the caller. The router's
existing `configuration_error` rewrite keeps the message as the setting part, so the
error now reads "missing required setting `api_key (dependency
github:aimlapi/atomic-router-plugins:atomic_router_provider_apollo.wasm)` for plugin
…jobs.wasm" instead of blaming the calling plugin (`jobs` has no settings).

**Why.** Probing a missing dependency key through `jobs_get_contacts` (apollo api_key
cleared) produced "missing required setting `api_key` for plugin …jobs.wasm; … PUT
…/jobs…/api_key" — the jobs plugin declares no settings, so the message misdirected the
fix to the wrong plugin. `HostError::Provider` carries no plugin field, so the dependency
key is added at the one place that knows it (the `call-plugin` boundary).

**Cost.** A nested `missing_setting` message changes shape (the `details.setting` and
`details.plugin_id` still name the caller and the bare setting word); other provider
errors pass through verbatim.

**Refs.** `crates/provider-host/src/invoke.rs` (`map_nested_error`),
`crates/ingress/src/attempts.rs`, `crates/mcp/src/tools.rs`, D148, D203, D346.

**Tests.** `atomic-router-provider-host` unit
`invoke::tests::missing_setting_from_a_dependency_names_the_dependency`.
