# Plugin registries

A registry is a GitHub repository whose default branch holds a `registry.json`
index (schema 1) and whose releases hold the provider `.wasm` assets the index
describes. The default registry is `github:aimlapi/atomic-router-plugins`.

## Registry index schema

`registry.json` lives at the repository root. Unknown fields are ignored so
the schema can grow additively; a breaking change bumps `"schema"` to `2`.
The JSON Schema 2020-12 contract is `registry.schema.json` in the registry repo.

```json
{
  "schema": 1,
  "name": "atomic-router-plugins",
  "description": "Official atomic-router provider plugins",
  "homepage": "https://github.com/aimlapi/atomic-router-plugins",
  "generated_at": "2026-12-27T00:00:00Z",
  "plugins": [
    {
      "id": "openrouter",
      "name": "OpenRouter",
      "description": "Chat and embedding models via OpenRouter with live pricing.",
      "author": "aimlapi",
      "homepage": "https://openrouter.ai",
      "category": "llm",
      "tags": ["chat", "embedding"],
      "version": "v0.1.0",
      "contract": "0.4.0",
      "min_router_version": "0.5.0",
      "asset": "atomic_router_provider_openrouter.wasm",
      "sha256": "3f0c1e9b2a7d4c8e5f60112233445566778899aabbccddeeff00112233445566",
      "size_bytes": 512345,
      "dependencies": []
    }
  ]
}
```

| Field | Rule |
| --- | --- |
| `schema` | integer `1`; a newer schema reports `invalid registry index: schema N is newer than this router supports (schema 1) — update atomic-router` |
| `name`, `description`, `homepage`, `generated_at` | optional strings ≤ 256; `name` defaults to the repo name |
| `plugins` | array of at most 256 entries |
| `id` | `^[a-z0-9][a-z0-9_]{0,31}$`, unique, and equal to `short_plugin_name("github:x/y:" + asset)` |
| `name`, `description`, `author` | required strings ≤ 64 / ≤ 200 / ≤ 64 |
| `homepage` | optional `https://` URL ≤ 256 |
| `category` | optional `^[a-z0-9-]{1,32}$` |
| `tags` | at most 8 × `^[a-z0-9-]{1,24}$` |
| `version` | required release tag `^v\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$` |
| `contract` | required provider contract version `^\d+\.\d+\.\d+$` |
| `min_router_version` | optional SemVer 2.0.0 |
| `asset` | required `^atomic_router_provider_[a-z0-9_]+\.wasm$` |
| `sha256` | required 64 lowercase hex characters (SHA-256 of the asset bytes) |
| `size_bytes` | optional integer; when present the downloaded length must match |
| `dependencies` | optional ≤ 16 plugin ids, each present in the same index |

Install gates: the entry's `contract` must equal the host provider contract
version (`0.3.0` for router v0.4.x) and `min_router_version` must be ≤ the
running router version; otherwise the install is a 409 `conflict`.

## Publishing a registry

1. Build the provider `.wasm` assets and publish them as GitHub release assets
   under an exact tag (`vX.Y.Z`).
2. Generate `registry.json` with `registry-gen` (in the plugins repo): every
   entry carries the asset's `sha256` and optional `size_bytes`.
3. Commit `registry.json` to the default branch after the release assets exist.
   Tags are immutable; an older index stays readable at `raw/<tag>/registry.json`
   and the router always reads `raw/HEAD/registry.json`.

## Install sources

- Primary: `https://github.com/<owner>/<repo>/releases/download/<tag>/<asset>`
  and `file:/abs/path.wasm` (also `file:///abs/path.wasm`,
  `file://localhost/abs/path.wasm`).
- `https://github.com/<owner>/<repo>/releases/latest/download/<asset>` resolves
  the latest release tag at install and pins it in `source_ref`.
- Aliases: `github:<owner>/<repo>:<tag>:<asset>` and `/abs/path.wasm`.
- Registry installs: `registry:<plugin-id>` (the default registry,
  `[registries] default[0]`) or `registry:<owner>/<repo>:<plugin-id>`.

Tags are exact (a 404 hint suggests the latest tag, never rewrites it).
Installing from a registry resolves the entry's `version` and `asset` to a
derived `github:<owner>/<repo>:<version>:<asset>` id, verifies `sha256` and
`size_bytes` before installing, and applies the same `expected_sha256` map to
same-tag dependencies installed in the closure.

Cross-key migration: `admin_plugins_install` accepts an optional body field
`replace: "<installed plugin id or ref>"`. After the new plugin installs
successfully the old row is removed, while its operator setting values,
operator prices and `/data` directory move to the new key. Replacing the plugin
being installed, or a plugin with a different short name, is a 400
`invalid_request`. `admin_registries_plugins` marks entries whose short name is
installed under another key (`installed_elsewhere`) so the UI can offer Replace.

`[plugins] default` accepts `registry:` ids; boot expands them against the
synced index before fetching.

## Admin ops

| # | MCP tool | REST | Result |
| --- | --- | --- | --- |
| 30 | `admin_registries_list` | `GET /api/v1/admin/registries` | `{items: [registry_json]}` |
| 31 | `admin_registries_get` | `GET /api/v1/admin/registries/{registry_id}` | `registry_json` |
| 32 | `admin_registries_add` | `POST /api/v1/admin/registries` `{source}` | `registry_json` after a first sync |
| 33 | `admin_registries_remove` | `DELETE /api/v1/admin/registries/{registry_id}` | `{id, state: "removed"}` |
| 34 | `admin_registries_sync` | `POST /api/v1/admin/registries/{registry_id}/sync` | `registry_json` (with `sync_error` on failure) |
| 35 | `admin_registries_plugins` | `GET /api/v1/admin/registries/{registry_id}/plugins` | `{registry: registry_json, items: [registry_plugin_json]}` |

`registry_json` is `{id, kind, state, repo, synced_at, last_checked_at,
plugin_count, index_sha256, sync_error, added_at, updated_at}` (never the raw
index or ETag). `registry_plugin_json` is the index entry plus `installed`,
`installed_plugin_id`, `installed_version`, `update_available`, `compatible`,
`router_version_ok`, `installed_elsewhere`, `installed_elsewhere_plugin_id`.

`source` accepts `owner/repo`, `github:owner/repo` or
`https://github.com/owner/repo`; the canonical identity is
`github:<owner>/<repo>`. Removing a custom registry deletes its row; a default
registry becomes `state: "removed"` and boot never re-seeds it. Adding a
`removed` registry again re-activates it.

## Caching, offline and trust

- The index is fetched from `{ATOMIC_ROUTER_GITHUB_BASE_URL}/<owner>/<repo>/raw/HEAD/registry.json`
  with `If-None-Match` (a `304` bumps `last_checked_at` and clears `sync_error`).
- The body is capped at 1 MiB and validated strictly; invalid or failed syncs
  keep the last good cached index and expose `sync_error` (browsing and installs
  keep working offline from the cache until a first successful sync).
- `[registries] sync_interval_s` (default `21600`, `0` = manual) drives the
  background sync loop (checked every 60 s); `[timeouts] registry_sync_ms`
  (default `15000`, `1000..=120000`) bounds one index fetch.
- Trust is the GitHub owner plus the per-entry `sha256` verified before install;
  registry indexes are not minisign-signed in v1 (see Q89 in
  `spec/open-questions.md`).
- `ATOMIC_ROUTER_GITHUB_TOKEN` is sent to the `github.com` origin and to
  `raw.githubusercontent.com` (private registries); it is never attached to a
  foreign redirect host.
