# Flow — Provider load, install and refresh (D48, D49, D57, D77)

- **Trigger.** Process start; `admin_plugins_install` / `admin_plugins_remove` /
  `admin_plugins_refresh`; or a lazy lookup miss.
- **Preconditions.** Boot config loaded; `store` migrated; managed directory exists.

```mermaid
sequenceDiagram
    autonumber
    participant Boot as atomic-router boot
    participant Cfg as config
    participant Ctl as control
    participant Cat as catalog
    participant H as provider_host
    participant P as plugin (wasm)
    participant S as store
    participant Ad as Admin (REST / MCP tool)

    Boot->>Cfg: read config.toml (once)
    Cfg-->>Boot: listeners · db path · managed_dir · default plugins · timeouts · limits
    Boot->>S: open DB, migrate
    loop each [plugins] default id
        alt plugin key not installed
            Boot->>Ctl: install(id)
        else already installed (any tag)
            Note over Boot: skip — boot never changes an installed version
        end
        Note over Boot: fetch/install failure → warn, boot continues (D77)
    end
    loop every active plugin (describe_ms, described_at updated)
        Boot->>H: instantiate · describe()
        H->>P: describe()
        P-->>H: descriptor
        H-->>Boot: descriptor → validate → catalog rows + settings descriptors
    end

    Ad->>Ctl: plugins_install(source)
    Ctl->>Ctl: fetch GitHub asset (≤64 MiB) or copy local .wasm · sha256
    Ctl->>H: instantiate (component type atomic-router:provider@0.4.0 exact) · describe() (describe_ms)
    H->>P: describe()
    P-->>H: descriptor
    alt wrong contract / type
        Ctl->>S: module copied; persist plugin record status=incompatible (contract, actionable status_error, hosts='[]', described_at=0; no catalog rows, no hook); return Plugin
    else valid descriptor (invalid_descriptor / invalid_skill → 400 rollback)
        Ctl->>S: one transaction — plugin record (active, described_at) + settings descriptors + catalog rows
        Ctl->>H: install() (install_ms; sees install settings else declared defaults, D87, D107)
        H->>P: install()
        alt install ok
            P-->>Ctl: ok → plugin active
        else install error / trap
            Ctl->>S: rollback record, catalog rows, module, new data dir (update: restore previous record, module, catalog rows, D99) → install_failed (stage install|describe)
        end
    end

    Ad->>Ctl: plugins_refresh(id)
    Ctl->>H: describe()
    P-->>H: descriptor
    Ctl->>Cat: validate · upsert models/entries/skills/settings, described_at; keep operator prices & values; drop gone rows

    Cat->>H: model or tool lookup miss → lazy describe() when described_at older than refresh_min_interval_ms (single flight; tools/list and search_tool never refresh, D99)
    H->>P: describe()
    P-->>H: descriptor
    Cat->>Cat: validate · rebuild · retry the lookup once (still missing → unknown_model / -32602)
```

## Failure paths

- **Wrong contract (package version or `describe().contract` not exactly
  `atomic-router:provider@0.4.0`, D84, D147, D257, D270)**: install copies the module, persists a
  plugin record with `status = 'incompatible'`, an actionable `status_error` (a 0.3.0
  wasm must be rebuilt/refreshed — the default aimlapi plugin is refreshed by `[update]
  update_plugins` from this repo's old tag, the other eight by registry reinstall/update), `hosts = '[]'`, `described_at = 0`, no catalog
  rows, `install()` not run; reinstall (update) replaces it. **Invalid
  descriptor/skill**: 400 `invalid_descriptor` / `invalid_skill` (`details.errors`), or 409
  `conflict` for a reserved name / same-descriptor `mcp_name` collision; on install,
  rollback and nothing persisted; on refresh (admin or lazy) the last good catalog and
  `described_at` stay, `status = 'error'` with `status_error`, and the admin refresh
  returns the 400/409 (D84, D99, D108). **Describe trap/timeout**: a GitHub-source install
  fails `install_failed` (stage `describe`), rollback; a local-source install fails 400
  `invalid_request` (`details.field = "source"`, D136); refresh marks `status = error` and keeps
  the last good catalog (lazy), and an admin refresh returns 200 `Plugin` with
  `status = error` (D77, D81, D84, D109). A successful refresh sets `status = active` and
  clears `status_error` (D99).
- **Install hook fails or traps/timeouts**: rollback, `install_failed` (stage `install`)
  (D77, D82); on an update the previous record, module and catalog rows are restored and
  child rows, setting values, data dir and operator prices keep their state (D99).
- **Boot default plugin fetch/install fails**: warning, boot continues; retried next boot or
  by `admin_plugins_install` (D77).
- **Remove**: unload from `provider_host`, delete record/catalog rows and the plugin's
  `plugins/<slug>/` directory including data (D63, D77).


## Dynamic catalogs and dependencies (D147, D148)

```mermaid
sequenceDiagram
    autonumber
    participant Loop as catalog_sync_loop (composition root)
    participant Ctl as control
    participant H as provider_host
    participant P as dynamic plugin (wasm)
    participant D as dependency plugin (wasm)
    participant Cat as catalog
    participant S as store

    Note over Ctl: install: resolve dependencies first (topological, each atomic); a dependency failure → install_failed stage=dependency, dependent rolled back (D148)
    Note over Ctl: install with catalog_ttl_s > 0 and required settings satisfied: sync() → describe() → re-ingest; sync failure keeps catalog, sets sync_error, plugin stays active (D147); unset required setting → no sync(), synced_at unchanged, missing_settings (D184)
    Note over Ctl: admin_settings_set on a dynamic plugin sets synced_at = 0 and notifies the loop (D185)
    Loop->>S: active plugins where catalog_ttl_s > 0, missing_settings empty and now − synced_at ≥ ttl·1000
    Loop->>Ctl: refresh_plugin (single flight)
    Ctl->>H: describe() (snapshot) → sync() (sync_ms) → describe()
    H->>P: sync(); describe()
    P-->>H: ok / provider-error; descriptor (snapshot entries)
    Ctl->>Cat: validate · replace rows (gone rows dropped) · synced_at / sync_error
    Ctl->>S: plugin row
    Note over P: invoke → call-plugin(plugin, surface, model?, entry?, payload)
    P->>H: call-plugin (async import)
    H->>H: dependency declared? installed? entry/model in dependency catalog? depth ≤ 8?
    H->>D: nested invoke (dependency settings/hosts//data/deadline)
    D-->>H: response envelope / provider-error
    H-->>P: call-result / provider-error
    H->>S: nested request_attempts row on the caller's request (plugin_id = dependency, usage, cost)
```

- **Sync**: `sync()` runs under `sync_ms` with the standard CPU/memory budget; while a
  required setting is unset the host skips `sync()` (no-op), leaves `synced_at` unchanged
  (still due) and lists the setting in `missing_settings` (D184). Admin refresh, a setting
  change on a dynamic plugin (wakes the loop through a `Notify`, D185) and the background
  loop call it; boot and lazy lookup-miss refresh read the snapshot only. An in-flight
  setting change leaves the plugin due for the next pass.
- **Errors**: dependency not declared `400 dependency_not_declared`; dependency not
  installed/incompatible `502 dependency_unavailable`; missing entry/model
  `404 unknown_entry` / `unknown_model`; `realtime` nested `400 unsupported_surface`; depth
  `502 dependency_depth`; host timeout `504 timeout`; the dependency's own `provider-error`
  passes through. A failed nested call records a failed attempt row and returns the error to
  the caller, which decides.
- **Remove**: 409 `conflict` with `details.dependents` unless `force=true`; forced removal
  leaves dependents installed with `missing_dependencies`.

## v0.5.0 additions (best-effort, D51): registry install, plugin update, lazy boot, OAuth

```mermaid
sequenceDiagram
    autonumber
    participant Ad as Admin (REST / MCP)
    participant Ctl as control (plugins · registries · plugin_updates · oauth)
    participant Reg as registry index (GitHub raw/HEAD)
    participant H as provider_host
    participant O as crates/oauth
    participant S as store

    Note over Ctl: boot: seed [registries] default (github:aimlapi/atomic-router-plugins) · seed registry table (0007) · sync when stale (IF-NONE-MATCH → 304 / 2xx index, ≤1 MiB, schema 1, ≤256 entries)
    Ad->>Ctl: plugins_install(source = registry:<id> | URL | file:/abs | alias, replace?)
    Ctl->>Reg: index sync when stale (registry_sync_ms) — cached index fallback offline
    Reg-->>Ctl: index entry (version, asset, sha256, size_bytes, contract, min_router_version, dependencies)
    Ctl->>Ctl: contract gate (409 conflict contract_incompatible / router_version_too_old)
    Ctl->>Ctl: fetch derived github:<registry repo>:<version>:<asset> · verify sha256/size (502 stage=verify)
    Ctl->>S: install dependencies (expected sha map) · install plugin · registry_id · replace: move settings/prices//data
    Ctl->>H: compile_async → cache → describe() → write descriptor_json/descriptor_hash (0010)

    Note over Ctl: [update] plugin_check_interval_s (6 h, 0 manual, enabled=false disables): registry index is the version source (1 ETag GET), github: → /releases/latest cached in plugin_source_tags, local: never; offered when newer + exact contract + min_router_version <= current
    Ad->>Ctl: admin_plugins_updates_check → rows in plugin_updates (compatible, incompatibility) · admin_plugins_update(id) / update_all (DTO order, rollback on failure; Plugin.update)
    Ad->>Ctl: admin_plugin_oauth_start(id) — descriptor.oauth (oauth_configs, D280) → discovery (9728→8414) → DCR (7591) → PKCE S256 + state
    Ctl->>O: start flow (oauth_flows) · browser open (unless ATOMIC_ROUTER_NO_BROWSER=1 / [oauth] open_browser=false)
    O->>S: pending flow (state, code_verifier, expires_at)
    Note over O: GET /oauth/callback on admin listener (no bearer): state + iss check → token exchange → oauth_grants (access/refresh/expires_at) → HTML only
    O->>H: settings snapshot injects get_setting("oauth") = current access token; single-flight refresh before expiry (refresh_skew_s), rotation persisted; needs_reauth on invalid_grant
    Ad->>Ctl: admin_plugin_oauth_status (lazy device poll) / complete {redirect_url} / disconnect (revoke + delete)

    Note over H: lazy boot: snapshot_valid (descriptor hash, module sha256, contract) → restore catalog with no compile; stale/missing → descriptor sweep (descriptor_sweep_interval_s, catalog_sync_concurrency); due-time sync from plugins_due_sync; caches bounded LRU + precompiled cache under <managed_dir>/cache/wasmtime
```

- **Registry install**: source grammar and errors in `data-shapes.md` §6; index schema and
  trust in `docs/registry.md`; `replace` migrates an installed plugin (settings values,
  operator prices, `/data`). Dependency closure verifies `expected_sha256`.
- **Plugin update**: `PluginUpdateOutcome` per plugin; update-all is dependency-first and
  continues after a failure; settings/prices/`/data` survive; incompatible entries are
  skipped; `enabled = false` → 409 `update_disabled`.
- **Lazy boot / caches**: readiness compiles nothing (snapshot fast path); descriptor sweep
  and due-time catalog sync run bounded; `[limits]` cache keys in `data-shapes.md` §2/§9.
- **OAuth**: `crates/oauth` discovery/DCR/PKCE/state/`iss`/refresh/revocation; tokens only
  in SQLite (0600); never returned by ops, settings (`kind: "oauth"` value `null`), records
  or logs; `missing_setting` when no grant; `needs_reauth` on `invalid_grant`.
