---
name: atomic-router-plugins
description: Operate atomic-router plugins — install by GitHub id or local wasm, default plugins, dynamic catalog sync and TTL, dependencies and combo plugins, settings, refresh, remove guard, local development.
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
- `admin_plugins_refresh` re-describes and, for a dynamic plugin, calls `sync()` first.
- `admin_plugins_remove` deletes record, catalog rows, module and data dir; **409
  `conflict` with `details.dependents`** when another installed plugin depends on it —
  pass `force=true` to remove anyway (dependents then show `missing_dependencies` and
  their calls answer `dependency_unavailable`).
- Private forks: set `ATOMIC_ROUTER_GITHUB_TOKEN` for the router process (asset fetch and
  latest-tag lookup); a tokenless 404 names the env var.

## Dynamic catalogs and sync

- `descriptor.catalog_ttl_s` (seconds; 0 = static) declares when the snapshot is stale.
- `sync()` pulls the provider's live list and rewrites the snapshot; `sync_ms` (default
  180 s) bounds one sync. With a required setting (API key) unset, `sync()` is a no-op —
  a keyless default install succeeds quickly.
- Sync triggers: after `install()` with the TTL set, on `admin_plugins_refresh`, and from
  the background loop every `catalog_check_interval_s` (60 s) when
  `now - synced_at >= catalog_ttl_s`. Setting an API key makes the catalog appear on the
  next loop tick (≤ 60 s) or immediately via `admin_plugins_refresh`.
- A sync failure keeps the previous snapshot, sets `Plugin.sync_error` and leaves
  `status = active`; a describe failure keeps the last good catalog and sets
  `status = error` (D99, D109). Removed provider entries disappear on the next ingest;
  operator price edits on surviving rows are kept.
- Caps: ≤ 8192 models, ≤ 8192 entries, ≤ 64 settings, ≤ 64 hosts, ≤ 16 skills, ≤ 16
  dependencies, ≤ 16 MiB descriptor. Measured: fal 1,500 endpoints, aimlapi 1,511 rows / 793 ids →
  448 models + 979 Agent Tools, openrouter 489 models, monid 5,202 endpoints, hirebase 16
  static tools, Atomic Mail 14 MCP tools, Jev 2 aliases + 3 versioned ids.
- Large catalogs: `tools/list` is 100 per page (53 pages for monid); `search_tool` picks
  one entry. Chat tool merge defaults to `[tools] merge = "matching"` with
  `merge_max = 64`; `all`/`off` and `merge_max` are in `config.toml` (D140, D147).

## Dependencies and combo plugins

- `descriptor.dependencies` lists plugin ids (`github:<org>/<repo>:<tag>:<asset>`,
  `github:<org>/<repo>:<asset>`, or `local:<stem>`); ≤ 16, no self, no cycles.
- Install resolves missing dependencies recursively (key form: same repo → the dependent's
  tag, else the repository's latest release) and installs them first; if one fails the
  dependent is rolled back with `install_failed` (`details.stage = "dependency"`,
  `details.dependency`) while already-installed dependencies stay. A missing `local:<stem>`
  is 400 `invalid_request` (`details.field = "dependencies"`).
- A plugin calls a dependency only through the host `call-plugin` import; the host checks
  the declaration and the dependency's catalog entry/model. Dependencies keep their own
  settings (a combo declares none of their keys). Every nested call is recorded as an
  attempt row on the same request, cost attributed to the dependency (budget included).
- Example: the `jobs` combo depends on `hirebase`, `atomic-mail` and `jev` — install
  `jobs` and the three come with it.

## Settings

`admin_settings_list` / `admin_settings_set` (REST or MCP) or the admin UI; secret values
are masked `"••••"` (`reveal=true` plaintext only over REST with the bearer, or over MCP
with the admin bearer or `[mcp] reveal_secrets = true`). A setting change hot-swaps for
the next invocation. Keys needed per workflow: `docs/keys-needed.md` in the repository.
