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
    Ctl->>H: instantiate (component type atomic-router:provider@0.1.0 exact) · describe() (describe_ms)
    H->>P: describe()
    P-->>H: descriptor
    alt wrong contract / type
        Ctl->>S: persist plugin record status=incompatible (contract, status_error; no catalog rows, no hook); return Plugin
    else valid descriptor (invalid_descriptor / invalid_skill → 400 rollback)
        Ctl->>S: one transaction — plugin record (active, described_at) + settings descriptors + catalog rows
        Ctl->>H: install() (install_ms; sees declared defaults, D87)
        H->>P: install()
        alt install ok
            P-->>Ctl: ok → plugin active
        else install error / trap
            Ctl->>S: rollback record, catalog rows, module, new data dir → install_failed (stage install|describe)
        end
    end

    Ad->>Ctl: plugins_refresh(id)
    Ctl->>H: describe()
    P-->>H: descriptor
    Ctl->>Cat: validate · upsert models/entries/skills/settings, described_at; keep operator prices & values; drop gone rows

    Cat->>H: lookup miss → lazy describe() when described_at older than refresh_min_interval_ms (single flight)
    H->>P: describe()
    P-->>H: descriptor
    Cat->>Cat: rebuild · retry the lookup once (still missing → unknown_model / not found)
```

## Failure paths

- **Wrong contract (package version or `describe().contract` not exactly
  `atomic-router:provider@0.1.0`, D84)**: install returns a persisted plugin record with
  `status = 'incompatible'`, `status_error` set, no catalog rows, `install()` not run;
  reinstall (update) replaces it. **Invalid descriptor/skill**: 400 `invalid_descriptor` /
  `invalid_skill` (`details.errors`), rollback, nothing persisted. **Describe trap/timeout**:
  install fails `install_failed` (stage `describe`), rollback; refresh marks `status = error`
  and keeps the last good catalog (D77, D81, D84).
- **Install hook fails or traps/timeouts**: rollback, `install_failed` (stage `install`)
  (D77, D82).
- **Boot default plugin fetch/install fails**: warning, boot continues; retried next boot or
  by `admin_plugins_install` (D77).
- **Remove**: unload from `provider_host`, delete record/catalog rows and the plugin's
  `plugins/<slug>/` directory including data (D63, D77).
