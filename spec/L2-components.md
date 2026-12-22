# L2 — Components

The modules inside the `atomic-router` binary, their edges, and the invariants between them.
C4 *component* level.

```mermaid
flowchart LR
    ingress["ingress<br/>standardised API listeners<br/>wire-format detection · any key (D15)"]
    mcp["mcp<br/>MCP server: tools · tool search<br/>router admin"]
    routing["routing<br/>target selection · policy"]
    translation["translation<br/>wire format ↔ normalized<br/>Switchyard codecs"]
    provider_host["provider_host<br/>Wasmtime · normalized boundary<br/>calls · streams"]
    catalog["catalog<br/>models by name → fallback chains<br/>tools · capabilities · prices"]
    control["control<br/>admin HTTP API"]
    config["config<br/>boot settings file (read once)"]
    store[("store<br/>SQLite database<br/>providers · keys · settings · aliases · records")]
    telemetry["telemetry<br/>one record per request"]

    ingress -->|"ask target"| routing
    ingress -->|"normalized request"| provider_host
    ingress -->|"cross-format"| translation
    translation --> provider_host
    routing -->|"reads facts"| catalog
    provider_host -->|"descriptors"| catalog
    provider_host -->|"invoke · stream"| modules["provider modules"]
    control -->|"load · unload · configure"| provider_host
    control --> catalog
    control -->|"writes"| store
    config --> store
    mcp -->|"resolve entry"| catalog
    mcp -->|"opaque invoke"| provider_host
    mcp -->|"admin parity"| control
    ingress --> telemetry
    mcp --> telemetry
    provider_host --> telemetry
    telemetry -->|"records"| store
```

## Invariants

1. **Only `translation` imports Switchyard.** It decodes client wire formats into the
   normalized model and encodes normalized streams back (D2). The wasm boundary is one generic
   opaque `invoke` (D26); no Switchyard type crosses into a provider module.
2. **Only `provider_host` imports Wasmtime.** No wasm type crosses into the data plane (D3).
3. **`routing` is policy, not transport.** It reads `catalog` facts and returns a target; it
   never sees bytes or wire formats.
4. **No wire format crosses the wasm boundary.** A provider module receives one opaque
   `(surface, model, payload)` call and returns an opaque result or stream (D13, D26).
5. **Every request is recorded by `telemetry`** — passthrough included.
6. **`control` is the only writer of the database**; `config` only reads the boot settings
   file (once, at start — D33); `store` is the only module that touches the database.
7. **The router is transparent.** It checks nothing it does not need to route, rewrites
   nothing, and returns the provider module's answer — error or success — as it is (D16).
8. **The MCP surface is a peer of the HTTP API (D27).** Its tool calls resolve through
   `catalog` and go to `provider_host`; its model tools go through `routing`; its admin tools
   call `control`.

## Components

| Component | Owns | Never does |
| --- | --- | --- |
| `ingress` | standardised API listeners, wire-format detection, request identity; accepts any key (D15) | provider calls, translation, policy, validation |
| `mcp` | the MCP server: tools for media, tools and standardised models; `search_tool` — hybrid full-text + semantic search (D28); router-admin tools with HTTP-API parity (D27); skills over the MCP Skills extension (D41); `instructions` pointing at the router's own skills (D47) | bytes, formats |
| `routing` | walks the price-sorted fallback chain for the named model; fails over on the first error or timeout, no retries (D18, D22) | bytes, formats |
| `translation` | Switchyard codecs: client wire format ↔ normalized request/stream | network, policy, wasm |
| `provider_host` | wasm lifecycle, the generic opaque `invoke`, streams, timeouts; sandbox: default-deny WASI, per-request host allowlist, epoch CPU budget, memory limit (D31); supplies the settings a module declares from `store` (D24) | wire formats, policy |
| `catalog` | models by bare name, each with a fallback chain across the providers that serve it, plus operator aliases (D18); tools, capabilities, prices; the tool search index — full-text + semantic (D28); exposed whole to clients (D15) | serving requests |
| `control` | operator operations over the admin HTTP API: providers, keys, catalog, aliases, records | the data path |
| `telemetry` | one record per request in `store`: model, provider, wire format, status, latency, tokens, cost, error — no content; read via the admin API (D25) | blocking a request |
| `config` | the boot settings file — TOML at `~/.atomic-router/config.toml` or `--config <path>` (D45), read once at start: listen addresses, database path, the plugins installed by default (D43) | owning runtime state |
| `store` | the local SQLite database — providers, keys, settings, aliases, records (D20, D24) | business logic |

## Open

- The MCP surface: revision, transport, tool naming, tool search, standardised models as
  tools — Q42.
- The opaque call envelope — target addressing, input/output shapes, errors — Q43.
- MCP admin tools: which operations, and parity with the HTTP admin API — Q44.
- Realtime protocol coverage in v1 — Q45.
- Reliability-aware re-ordering of the chain — Q37.
- The default timeout and whether it is configurable — Q38.
- Whether a caller can pin a provider — Q26.
- The admin API's shape — endpoints, request shapes, port, auth — Q31.
- Boot settings — how the router learns its port and database path — Q32.
- The SQLite schema — Q39.
- The shape of a value a module declares (name, type, required, default) — Q40.
