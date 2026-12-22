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
    loop every active plugin
        Boot->>H: instantiate · describe()
        H->>P: describe()
        P-->>H: descriptor
        H-->>Boot: descriptor → catalog rows + settings descriptors
    end

    Ad->>Ctl: plugins_install(source)
    Ctl->>Ctl: fetch GitHub asset (≤64 MiB) or copy local .wasm · sha256
    Ctl->>H: validate component · describe() (contract 0.1.x)
    H->>P: describe()
    P-->>H: descriptor
    Ctl->>S: one transaction — plugin record + catalog rows (status active)
    Ctl->>H: install()
    H->>P: install()
    alt install ok
        P-->>Ctl: ok → plugin active
    else install error
        Ctl->>S: rollback record, catalog rows, module, new data dir → install_failed
    end

    Ad->>Ctl: plugins_refresh(id)
    Ctl->>H: describe()
    P-->>H: descriptor
    Ctl->>Cat: upsert models/entries/skills/settings; keep operator prices & values; drop gone rows

    Cat->>H: lookup miss → lazy describe() (once per plugin per 10 s, single flight)
    H->>P: describe()
    P-->>H: descriptor
    Cat->>Cat: rebuild · retry the lookup once (still missing → unknown_model / not found)
```

## Failure paths

- **Describe fails or contract is not 0.1.x**: install fails (`incompatible` /
  `invalid_descriptor`); refresh marks `status = error` and keeps the last good catalog (D77).
- **Install hook fails**: rollback, `install_failed` (D77).
- **Boot default plugin fetch/install fails**: warning, boot continues; retried next boot or
  by `admin_plugins_install` (D77).
- **Remove**: unload from `provider_host`, delete record/catalog rows and the plugin's
  `plugins/<slug>/` directory including data (D63, D77).
