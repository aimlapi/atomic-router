# Flow — Provider load

- **Trigger.** Process start; or the operator adds/removes a provider module through `control`.
- **Preconditions.** Configuration is loaded and valid.

```mermaid
sequenceDiagram
    autonumber
    participant Boot as atomic-router boot
    participant Cfg as config
    participant Ctl as control
    participant H as provider_host
    participant P as provider module (wasm)
    participant Cat as catalog

    Boot->>Cfg: load configuration
    Cfg-->>Boot: provider module list + settings
    loop each configured module
        Boot->>H: instantiate module (Wasmtime)
        H->>P: describe()
        P-->>H: descriptor: wire formats · models · tools · capabilities · prices
        H->>Cat: register(descriptor)
    end
    Note over P,H: a module that fails to load or describe — TBD Q19

    Ctl->>H: add or remove a module at runtime
    H->>P: describe() / drop instance
    H->>Cat: register / unregister
    Note over Ctl,H: whether modules load at runtime or only at boot — TBD Q4 Q13
```

## Open

- Q4 (the descriptor and the invocation contract) · Q13 (hot reload) · Q19 (failure paths) ·
  Q6 (how credentials reach the module).
