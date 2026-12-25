---
name: atomic-router-plugins
description: Operate atomic-router plugins — install by GitHub id or local wasm, default plugins, dynamic catalog sync (auto-sync on key set, missing-key states, sync-now), dependencies and combo plugins, settings, remove guard, local development.
---

# atomic-router plugins (operator guide)

A plugin is a sandboxed WebAssembly provider module typed by `atomic-router:provider@0.2.0`.
It declares models, tools/media entries, skills, settings, hosts, dependencies and
`catalog_ttl_s`. **Catalogs are dynamic by default** (D147): the plugin syncs the
provider's live list into a JSON snapshot under its `/data`, and `describe()` returns it —
new models/tools/prices appear without a new plugin version; only a new API surface or
protocol shape needs one.

## Install, update, remove

- **GitHub id:** `github:<org>/<repo>:<tag>:<asset>` downloads the release asset at
  `https://github.com/<org>/<repo>/releases/download/<tag>/<asset>`. The eight shipped
  plugins live in `aimlapi/atomic-router`; `config/default.toml` lists them under
  `[plugins] default` and boot installs any whose key is missing (dependencies transitively).
- **Local `.wasm`** (`/abs/file.wasm`): only for developing/testing your own plugin.
- REST `POST /api/v1/admin/plugins` (bearer token from `<managed_dir>/admin.token`) or MCP
  `admin_plugins_install`; optional `settings` map sets values in the same call.
- Reinstalling the same key with a new tag is the update (data dir, settings, operator
  prices survive); reinstall an old tag to roll back. One installed version per key.
- `admin_plugins_refresh` ("Sync now") re-describes and, for a dynamic plugin, calls
  `sync()` first — the explicit force path; a setting change syncs automatically (below).
- `admin_plugins_remove` deletes record, catalog rows, module and data dir; **409
  `conflict` with `details.dependents`** when another installed plugin depends on it —
  pass `force=true` to remove anyway (dependents then show `missing_dependencies` and
  their calls answer `dependency_unavailable`).
- Private forks: set `ATOMIC_ROUTER_GITHUB_TOKEN` for the router process (asset fetch and
  latest-tag lookup); a tokenless 404 names the env var. Released tags are the asset
  source `[plugins] default` names (v0.2.1 here).
- **Short plugin references** (D203): `admin_plugins_get`, `admin_settings_list?plugin_id=`
  and `admin_settings_set` accept the plugin key, unique slug, unique short provider name
  or asset stem (`fal`, `atomic_router_provider_fal`); ambiguous → 409 `conflict`, unknown
  → 404 `not_found`, both with `details.candidates`.
- **Backup / self-heal** (D198): the backup set includes `plugins/` (every `module.wasm`
  and `data/`); a database-only restore re-fetches each active plugin's module from its
  recorded source id (GitHub ids need network; local `.wasm` must be restored) and
  reinstalls it keeping settings and operator prices; a failed heal marks `status =
  "error"` with `status_error`, and list/get agree. Files are 0600 (`module.wasm`, `/data`
  files) in 0700 dirs (`plugins/`, `plugins/<slug>/`, `data/`).

## Dynamic catalogs and sync

- `descriptor.catalog_ttl_s` (seconds; 0 = static) declares when the snapshot is stale.
- `sync()` pulls the provider's live list and rewrites the snapshot; `sync_ms` (default
  180 s) bounds one sync. With a required setting (API key) unset, `sync()` is a no-op
  and `synced_at` stays 0 — the plugin stays due and a keyless default install succeeds
  quickly (D184).
- **Needs api_key:** the admin `Plugin` JSON carries `missing_settings` (sorted unset
  required setting names, `[]` when satisfied), `models_count` and `entries_count`; the
  admin UI shows "Needs api_key — set the key to sync the full catalog" until the key is
  set. A static plugin (`catalog_ttl_s = 0`) stays `synced_at = 0` with the static catalog.
- **Sync triggers (D184, D185):** after `install()` with the TTL set; on
  `admin_plugins_refresh` ("Sync now"); **on `admin_settings_set` for a dynamic plugin —
  the background loop is woken immediately**, no refresh needed; and from the background
  loop every `catalog_check_interval_s` (60 s) when `now - synced_at >= catalog_ttl_s`.
  `catalog_check_interval_s = 0` disables the loop and the wake. A setting change while a
  sync is in flight keeps the plugin due and re-syncs the new configuration.
- A sync failure keeps the previous snapshot, sets `Plugin.sync_error` and leaves
  `status = active`; a describe failure keeps the last good catalog and sets
  `status = error` (D99, D109). Removed provider entries disappear on the next ingest;
  operator price edits on surviving rows are kept.
- Caps: ≤ 8192 models, ≤ 8192 entries, ≤ 64 settings, ≤ 64 hosts, ≤ 16 skills, ≤ 16
  dependencies, ≤ 16 MiB descriptor. Observed full catalogs (counts drift with upstream):
  fal ~1,500 endpoints, aimlapi ~448 models + ~982 Agent Tools, openrouter ~532 models,
  monid ~5,291 endpoints, hirebase 16 static tools, Atomic Mail 14 MCP tools, Jev 5
  models. Slow syncs (fal ~45 s, monid ~80 s, openrouter ~85 s) are expected.
- Large catalogs: `tools/list` is 100 per page (order: `search_tool`, 20 admin tools by
  name, catalog entries by `mcp_name`; `GET /mcp` is 405 `Allow: POST`; D204);
  `search_tool` ORs prefix terms, drops stopwords, ranks known-price entries first then
  bm25/price/name and adds a `hint` on zero results. Tool names resolve exact registered
  `mcp_name`, provider-qualified `<short>:<local_name>` (e.g. `fal:image_generate`,
  `<short>` = asset stem minus `.wasm`/`atomic_router_provider_`), then unique declared
  name; ambiguity lists priced-first candidates + an example (D201). Chat tool merge is
  `[tools] merge = "matching"` (whole words ≥ 3 chars, stopwords dropped) with
  `merge_max = 32`, count in `X-Atomic-Router-Merged-Tools` (D205).

## Dependencies and combo plugins

- `descriptor.dependencies` lists plugin ids (`github:<org>/<repo>:<tag>:<asset>`,
  `github:<org>/<repo>:<asset>`, or `local:<stem>`); ≤ 16, no self, no cycles.
- Install resolves missing dependencies recursively (key form: same repo → the dependent's
  tag, else that repository's latest release via `/releases/latest`) and installs them first; if one fails the
  dependent is rolled back with `install_failed` (`details.stage = "dependency"`,
  `details.dependency`) while already-installed dependencies stay. A missing `local:<stem>`
  is 400 `invalid_request` (`details.field = "dependencies"`).
- A plugin calls a dependency only through the host `call-plugin` import; the host checks
  the declaration and the dependency's catalog entry/model. Dependencies keep their own
  settings (a combo declares none of their keys). Every nested call is recorded as an
  attempt row on the same request, cost attributed to the dependency (budget included).
- Example: the `jobs` combo depends on `hirebase`, `atomic-mail` and `jev` — install
  `jobs` and the three come with it. Jobs tools validate the profile (`links` optional,
  14 required fields), parse a text resume locally on a Free plan, refetch text-less
  `jobs_match` objects with `hirebase_get_job` ($0.005), return estimate `limit: 0`
  totals, and preview `jobs_send_resume` as a normal result with recipient checks and a
  `no attachment` warning before `confirm: true` (D206–D208).

## Settings

`admin_settings_list` / `admin_settings_set` (REST or MCP) or the admin UI; secret values
are masked `"••••"` (`reveal=true` plaintext only over REST with the bearer, or over MCP
with the admin bearer or `[mcp] reveal_secrets = true`). The MCP plane is any-key unless
`[mcp] require_token = true` (then every `/mcp` request needs a configured
`[auth] data_tokens` token; D211). A setting change hot-swaps for
the next invocation, and on a dynamic plugin it resets the sync state and wakes the
catalog sync loop immediately (D185). Keys needed per workflow: `docs/keys-needed.md` in
the repository.
