# L1 — Containers

What runs. One process, its planes, the wasm modules it hosts, the local state it owns.
C4 *container* level.

```mermaid
flowchart TB
    clients["Clients<br/>agents · apps"] -->|"standardised APIs<br/>HTTP · SSE · WebSocket"| ingress
    mcpclients["MCP clients"] -->|"MCP over Streamable HTTP"| mcp
    operator["Operator"] -->|"admin HTTP API · MCP admin tools"| control

    subgraph proc["atomic-router — one process"]
        ingress["data plane<br/>standardised API listeners"]
        mcp["MCP server<br/>Streamable HTTP · JSON-RPC<br/>tools · tool search · skills · router admin"]
        control["control plane<br/>admin HTTP API"]
        host["provider host<br/>Wasmtime"]
        state[("SQLite database<br/>providers · keys · settings · aliases · records")]
        ingress --> host
        mcp --> host
        mcp --> control
        control --> host
        control --> state
        ingress -.->|"records"| state
    end

    mods["provider modules<br/>*.wasm components"] -.->|"loaded into"| host
    host -->|"provider's own wire"| upstream["Upstream provider APIs"]
```

## Annotations

- **Two faces to agents.** The standardised API listeners and the MCP server (D26, D27). The
  MCP server exposes everything non-standard (media, tools), the standardised models too,
  router-admin tools with feature parity with the admin HTTP API, and Agent Skills over the
  MCP Skills extension (D41).
- **Opaque calls are single request in → single response out.** The provider module
  encapsulates any multi-step conversation (uploads, ids, polls) — the router never sees it.
- **One binary, one process, one machine.** The data plane, MCP server, control plane and wasm
  host share the process (D1) on one developer's workstation (D10); nothing here is a sidecar.
  It binds the loopback interface only; any key the protocol requires is accepted (D15).
- **The router holds the provider keys.** Provider modules declare the credentials they need;
  the router accumulates the values and uses them on the client's behalf (D15, Q6).
- **Provider modules are the only extension unit.** One `.wasm` per provider, loaded into the
  provider host; it is both the connector and the catalog entry (D3). Routing, translation
  and telemetry are built-in code — no other plugin kind exists (D23). They are GitHub
  release assets addressed by `github:org/repo:tag:asset` (D29, D31) and run strongly
  isolated: default-deny capabilities, a per-request host allowlist, an epoch CPU budget and
  a memory limit (D31).
- **The provider host is the only code that runs wasm.** Everything else talks to the host,
  not to modules.
- **One SQLite database is the state and the settings** (D20, D24): providers, keys, any
  settings, aliases, records. All configuration is dynamic — changing a value there hot-swaps
  it; there are no config files for configuration (files may only declare defaults). One small
  boot settings file is read once at start (D33).
- **Three listeners (D46):** the data plane, the MCP plane and the admin API each have their
  own listener and port, so no traffic can block another face.
- **The operator's door is a local admin HTTP API only — no CLI** (D19) — plus the MCP admin
  tools that mirror it (D27). It is REST over the state under `/api/v1/admin` (D34, D37):
  every admin operation is an annotated Rust function from which one macro generates both
  the REST route and the MCP admin tool (D37). The prefix leaves room for a web UI later.
- Open: realtime sessions need a WebSocket path — mechanics Q9.
