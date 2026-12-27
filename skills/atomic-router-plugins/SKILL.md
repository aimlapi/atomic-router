---
name: atomic-router-plugins
description: Operate atomic-router plugins — install from the registry (registry:<id>), a GitHub release URL or a local wasm, the plugins repo, plugin updates, dynamic catalog sync (auto-sync on key set, missing-key states, sync-now), dependencies and combo plugins, settings and OAuth, remove guard.
---

# atomic-router plugins (operator guide)

A plugin is a sandboxed WebAssembly provider module typed by `atomic-router:provider@0.4.0`.
Plugins built for the old `0.3.0` contract are incompatible with v0.5.0 (`status =
incompatible`); reinstall or refresh them from the plugins repo
`aimlapi/atomic-router-plugins` (contract 0.4.0) or the v0.5.0 release assets.
It declares models, tools/media entries, skills, settings, hosts, dependencies and
`catalog_ttl_s`. **Catalogs are dynamic by default** (D147): the plugin syncs the
provider's live list into a JSON snapshot under its `/data`, and `describe()` returns it —
new models/tools/prices appear without a new plugin version; only a new API surface or
protocol shape needs one.

## Install, update, remove

- **Two worlds (D260–D273).** This repo ships `aimlapi` only (the sole `[plugins]
  default`, D249). The other seven — openrouter, fal, monid, hirebase,
  atomic-mail-agentic, jev, jobs — live in the default registry
  `github:aimlapi/atomic-router-plugins` v0.2.0 (contract 0.4.0, `min_router_version
  0.6.0`), boot-seeded from `[registries] default`. Install with `registry:<id>` or
  `registry:<owner>/<repo>:<id>`; add to `[plugins] default` to keep at boot.
- **Sources (D263).** Primary `https://github.com/<o>/<r>/releases/download/<tag>/<asset>`
  and `file:/abs/path.wasm`; aliases `github:<o>/<r>:<tag>:<asset>` and
  `/abs/path.wasm`; `…/releases/latest/download/<asset>` pins the latest tag at install;
  `registry:<id>` installs the index entry's pinned asset after verifying `sha256` and
  `size_bytes`. Tags are exact (a 404 hint suggests the latest). Relative `file:` paths
  are rejected with a hint. Source errors carry `details.hint`/`example`/`docs`;
  `install_failed` carries `details.stage` (`fetch`/`verify`/`describe`/`install`/
  `dependency`/`registry`).
- REST `POST /api/v1/admin/plugins` (bearer token from `<managed_dir>/admin.token`) or MCP
  `admin_plugins_install`; optional `settings` map sets values in the same call; optional
  `replace` names an installed plugin whose settings values, operator prices and `/data`
  move to the new key after success (the old per-provider GitHub keys → the registry keys;
  `admin_registries_plugins` reports `installed_elsewhere`).
- Reinstalling the same key with a new tag is the update (data dir, settings, operator
  prices survive); reinstall an old tag to roll back. One installed version per key.
- **Plugin updates (D265, D266).** The registry index is the version source (one ETag
  conditional GET per registry), `github:` plugins fall back to `/releases/latest`
  (cached per repo), `local:` never. Offered when newer + exact contract `0.4.0` +
  `min_router_version <= current`. `[update] plugin_check_interval_s = 21600` (6 h; `0`
  manual; `[update] enabled = false` disables the loop and check/apply, ops return 409
  `update_disabled`). Manual apply: `admin_plugins_updates` (`GET /plugins/updates`),
  `admin_plugins_updates_check` (`POST /plugins/updates/check`), `admin_plugins_update`
  (`POST /plugins/{id}/update`), `admin_plugins_update_all` (`POST /plugins/update-all`,
  dependency-first, incompatible skipped, a failure continues). `Plugin.update` carries
  the candidate; settings, operator prices and `/data` are preserved; a bad checksum or
  contract keeps the previous plugin. Different from `[update] update_plugins`, which
  only refreshes this repo's own default aimlapi plugin after a router update.
- Dynamic install returns after hook/describe with `synced_at = 0` and syncs in the
  background; `admin_plugins_refresh` ("Sync now") re-describes and, for a dynamic plugin,
  calls `sync()` first — the blocking force path (D216); a setting change syncs
  automatically (below).
- `admin_plugins_remove` deletes record, catalog rows, module and data dir; **409
  `conflict` with `details.dependents`** when another installed plugin depends on it —
  pass `force=true` to remove anyway (dependents then show `missing_dependencies` and
  their calls answer `dependency_unavailable`).
- **Registries (ops 30–35).** `admin_registries_list` (`GET /registries`),
  `admin_registries_get`, `admin_registries_add` (`POST /registries {"source":
  "owner/repo"}`), `admin_registries_remove`, `admin_registries_sync`,
  `admin_registries_plugins` (`GET /registries/{id}/plugins` → `{registry, items}` with
  `installed`, `update_available`, `compatible`, `installed_elsewhere`). Default registry
  first; a removed default stays removed. Index: `registry.json` schema 1 at the default
  branch root (ETag/304 cached, ≤ 1 MiB, ≤ 256 entries); trust = GitHub owner +
  per-entry `sha256` (no minisign on the index in v1, Q89). `[registries] sync_interval_s
  = 21600` (0 = manual); `[timeouts] registry_sync_ms = 15000`. Private registries:
  `ATOMIC_ROUTER_GITHUB_TOKEN` (sent to `github.com` / `raw.githubusercontent.com` only).
  Offline installs use the last good index. Admin UI → Plugins → Discover browses.
- Private forks: set `ATOMIC_ROUTER_GITHUB_TOKEN` for the router process (asset fetch,
  latest-tag lookup, private registries); a tokenless 404 names the env var. Released tags
  are the asset source `[plugins] default` names (e.g. `v0.5.0`).
- **Short plugin references** (D203): `admin_plugins_get`, `admin_plugins_refresh`,
  `admin_settings_list?plugin_id=` and `admin_settings_set` accept the plugin key, unique
  slug, unique short provider name
  or asset stem (`fal`, `atomic_router_provider_fal`); ambiguous → 409 `conflict`, unknown
  → 404 `not_found`, both with `details.candidates`.
- **Backup / self-heal** (D198): the backup set includes `plugins/` (every `module.wasm`
  and `data/`); a database-only restore re-fetches each active plugin's module from its
  recorded source id (GitHub/registry ids need network; local `.wasm` must be restored) and
  reinstalls it keeping settings and operator prices; a failed heal marks `status =
  "error"` with `status_error`, and list/get agree. Files are 0600 (`module.wasm`, `/data`
  files) in 0700 dirs (`plugins/`, `plugins/<slug>/`, `data/`).

## Dynamic catalogs and sync

- `descriptor.catalog_ttl_s` (seconds; 0 = static) declares when the snapshot is stale.
- `sync()` pulls the provider's live list and rewrites the snapshot; `sync_ms` (default
  45 min, D297) bounds one sync. With a required setting (API key) unset, `sync()` is a no-op
  and `synced_at` stays 0 — the plugin stays due and a keyless default install succeeds
  quickly (D184).
- **Needs api_key:** the admin `Plugin` JSON carries `missing_settings` (sorted unset
  required setting names, `[]` when satisfied), `models_count` and `entries_count`; the
  admin UI shows "Needs api_key — set the key to sync the full catalog" until the key is
  set. A static plugin (`catalog_ttl_s = 0`) stays `synced_at = 0` with the static catalog.
- **Sync triggers (D184, D185, D216):** after `install()` with the TTL set (install
  returns due, sync runs in the background); on `admin_plugins_refresh` ("Sync now",
  blocking); **on `admin_settings_set` for a dynamic plugin —
  the background loop is woken immediately**, no refresh needed; and from the background
  loop every `catalog_check_interval_s` (60 s) when `now - synced_at >= catalog_ttl_s`.
  `catalog_check_interval_s = 0` disables the loop and the wake. A setting change while a
  sync is in flight keeps the plugin due and re-syncs the new configuration.
- A sync failure keeps the previous snapshot, sets `Plugin.sync_error` and leaves
  `status = active`; a describe failure keeps the last good catalog and sets
  `status = error` (D99, D109). Removed provider entries disappear on the next ingest;
  operator price edits on surviving rows are kept.
- Hosts are `host[:port]` (any scheme/port unless given) or scheme-qualified
  `http://`/`https://`/`ws://`/`wss://host[:port]` (that scheme required, D225).
- Caps: ≤ 8192 models, ≤ 8192 entries, ≤ 16 KiB entry `input_schema`, ≤ 16 tags × 64
  chars, ≤ 64 settings, ≤ 64 hosts, ≤ 16 skills, ≤ 16 dependencies, ≤ 64 MiB descriptor
  (D297). A model or entry manifest may set optional `timeout_ms` (0 = no deadline, clamp
  30 days, D248). Observed full catalogs (counts drift): fal 1,497 per-model entries +
  2 helpers, aimlapi 448 models + 1,348 entries, openrouter 625 models + 133 entries,
  monid 5,300 entries + 9 embedding models, hirebase 16 static, Atomic Mail 14, Jev 5.
  Slow syncs: aimlapi ~10 min, fal ~17 min, monid first sync ~43 min budget-sliced
  (D325); openrouter ~17 s.
- Large catalogs: `tools/list` is 100 per page (order: `search_tool`, 39 admin tools by
  name, catalog entries by `mcp_name`; `GET /mcp` is 405 `Allow: POST`; D204);
  `search_tool` ORs terms (4+ chars prefix, shorter tokens exact), drops stopwords,
  ranks known-price entries first then name/tag-weighted bm25/price/name and adds a `hint`
  on zero results (D242). Tool names resolve exact registered
  `mcp_name`, provider-qualified `<short>:<local_name>` (e.g. `fal:image_generate`,
  `<short>` = asset stem minus `.wasm`/`atomic_router_provider_`), then unique declared
  name; ambiguity lists priced-first candidates + an example (D201). Chat tool merge is
  `[tools] merge = "matching"` (whole words ≥ 3 chars, stopwords dropped) with
  `merge_max = 32`, count in `X-Atomic-Router-Merged-Tools` (D205).

## Dependencies and combo plugins

- `descriptor.dependencies` lists plugin ids (`github:<org>/<repo>:<tag>:<asset>`,
  `github:<org>/<repo>:<asset>`, or `local:<stem>`); ≤ 16, no self, no cycles. The moved
  providers use plugins-repo ids (e.g. `jobs` →
  `github:aimlapi/atomic-router-plugins:atomic_router_provider_hirebase.wasm`); a registry
  index lists dependencies by registry plugin id (validated at sync: every id must exist
  in the same index).
- Install resolves missing dependencies recursively (key form: same repo → the dependent's
  tag, else that repository's latest release via `/releases/latest`) and installs them first; if one fails the
  dependent is rolled back with `install_failed` (`details.stage = "dependency"`,
  `details.dependency`) while already-installed dependencies stay. A missing `local:<stem>`
  is 400 `invalid_request` (`details.field = "dependencies"`).
- A plugin calls a dependency only through the host `call-plugin` import; the host checks
  the declaration and the dependency's catalog entry/model. Dependencies keep their own
  settings (a combo declares none of their keys). Every nested call is recorded as an
  attempt row on the same request, cost attributed to the dependency (budget included).
- Example: the `jobs` combo depends on `hirebase`, `atomic-mail-agentic` and `jev` — install
  `jobs` and the three come with it. Jobs tools validate the profile (`links` optional,
  14 required fields), parse a text resume locally on a Free plan, refetch text-less
  `jobs_match` objects with `hirebase_get_job` ($0.005), return estimate `limit: 0`
  totals, and preview `jobs_send_resume` as a normal result with recipient checks, a
  `no attachment` warning and a `preview_hash` that `confirm: true` must repeat (≤ 30 min
  old, D229; D206–D208).

## Settings

`admin_settings_list` / `admin_settings_set` (REST or MCP) or the admin UI **Plugins →
<plugin> → Settings**; secret values are masked `"••••"` (`reveal=true` plaintext only
over REST with the bearer, or over MCP with the admin bearer or `[mcp] reveal_secrets =
true`). The MCP plane is any-key unless `[mcp] require_token = true` (then every `/mcp`
request needs a configured `[auth] data_tokens` token; D211). A setting change hot-swaps
for the next invocation, and on a dynamic plugin it resets the sync state and wakes the
catalog sync loop immediately (D185). Kinds: `string`, `secret`, `bool`, `number`, `url`,
`oauth` — an `oauth` setting is always `null` and is connected by the host (discovery,
DCR, PKCE S256, state/`iss` checks, loopback callback `GET /oauth/callback` on the admin
listener, single-flight refresh with rotation): `admin_plugin_oauth_start` /
`admin_plugin_oauth_status` / `admin_plugin_oauth_complete` (paste the full redirect URL
when no browser, `ATOMIC_ROUTER_NO_BROWSER=1`) / `admin_plugin_oauth_disconnect`, the UI
OAuth control, or `atomic-router auth <plugin>`. The guest reads the access token via
`get_setting("oauth")`; tokens are never shown. Keys needed per workflow:
`docs/keys-needed.md` in the repository.
