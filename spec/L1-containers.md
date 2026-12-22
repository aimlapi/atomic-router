# L1 — Containers

What runs. One process, its planes, the wasm modules it hosts, the local state it owns.
C4 *container* level.

```mermaid
flowchart TB
    clients["Clients<br/>agents · apps"] -->|"HTTP · SSE · WebSocket"| ingress
    operator["Operator"] -->|"admin HTTP"| control

    subgraph proc["atomic-router — one process"]
        ingress["data plane<br/>client listeners"]
        control["control plane<br/>operator operations"]
        host["provider host<br/>Wasmtime"]
        state[("SQLite database<br/>providers · keys · settings · aliases · records")]
        ingress --> host
        control --> host
        control --> state
        ingress -.->|"records"| state
    end

    mods["provider modules<br/>*.wasm components"] -.->|"loaded into"| host
    host -->|"provider's native wire format"| upstream["Upstream provider APIs"]
```

## Annotations

- **One binary, one process, one machine.** The data plane, control plane and wasm host share
  the process (D1) on one developer's workstation (D10); nothing here is a sidecar. It binds
  the loopback interface only; any key the protocol requires is accepted (D15).
- **The router holds the provider keys.** Provider modules declare the credentials they need;
  the router accumulates the values and uses them on the client's behalf (D15, Q6).
- **Provider modules are the only extension unit.** One `.wasm` per provider, loaded into the
  provider host; it is both the connector and the catalog entry (D3). Routing, translation
  and telemetry are built-in code — no other plugin kind exists (D23).
- **The provider host is the only code that runs wasm.** Everything else talks to the host,
  not to modules.
- **One SQLite database is the state and the settings** (D20, D24): providers, keys, any
  settings, aliases, records. All configuration is dynamic — changing a value there hot-swaps
  it; there are no config files for configuration (files may only declare defaults).
- **Data plane and control plane are separate listeners** so operator traffic can never block
  agent traffic.
- **The operator's door is a local admin HTTP API only — no CLI** (D19): every operator action
  (providers, keys, aliases, catalog, records) is an HTTP call on the control-plane listener.
- Open: realtime sessions may need a WebSocket path — drawn as a protocol on the client edge,
  its mechanics are Q9.
