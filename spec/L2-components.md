# L2 — Components

The modules inside the `atomic-router` binary, their edges, and the invariants between them.
C4 *component* level.

```mermaid
flowchart LR
    ingress["ingress<br/>listeners · wire-format detection<br/>any key accepted (D15)"]
    routing["routing<br/>target selection · policy"]
    translation["translation<br/>wire format ↔ normalized<br/>Switchyard codecs"]
    provider_host["provider_host<br/>Wasmtime · normalized boundary<br/>calls · streams"]
    catalog["catalog<br/>models by name → fallback chains<br/>tools · capabilities · prices"]
    control["control<br/>admin HTTP API"]
    config["config<br/>boot settings (flags · env)"]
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
    ingress --> telemetry
    provider_host --> telemetry
    telemetry -->|"records"| store
```

## Invariants

1. **Only `translation` imports Switchyard.** It decodes client wire formats into the
   normalized model and encodes normalized streams back (D2). The wasm boundary mirrors that
   model in WIT (D13); no Switchyard type crosses into a provider module.
2. **Only `provider_host` imports Wasmtime.** No wasm type crosses into the data plane (D3).
3. **`routing` is policy, not transport.** It reads `catalog` facts and returns a target; it
   never sees bytes or wire formats.
4. **No wire format crosses the wasm boundary.** A provider module receives a normalized
   request and returns a normalized stream (D13).
5. **Every request is recorded by `telemetry`** — passthrough included.
6. **`control` is the only writer of the database**; `config` only reads boot settings
   (flags/env); `store` is the only module that touches the database.
7. **The router is transparent.** It checks nothing it does not need to route, rewrites
   nothing, and returns the provider module's answer — error or success — as it is (D16).

## Components

| Component | Owns | Never does |
| --- | --- | --- |
| `ingress` | client listeners, wire-format detection, request identity; accepts any key (D15) | provider calls, translation, policy, validation |
| `routing` | walks the price-sorted fallback chain for the named model; fails over on the first error or timeout, no retries (D18, D22) | bytes, formats |
| `translation` | Switchyard codecs: client wire format ↔ normalized request/stream | network, policy, wasm |
| `provider_host` | wasm lifecycle, normalized calls, streams, tool runs, timeouts; supplies the settings a module declares from `store` (D24) | wire formats, policy |
| `catalog` | models by bare name, each with a fallback chain across the providers that serve it, plus operator aliases (D18); tools, capabilities, prices; exposed whole to clients (D15) | serving requests |
| `control` | operator operations over the admin HTTP API: providers, keys, catalog, aliases, records | the data path |
| `telemetry` | one record per request in `store`: model, provider, wire format, status, latency, tokens, cost, error — no content; read via the admin API (D25) | blocking a request |
| `config` | boot settings from flags/env: listen addresses, database path; optional defaults files | owning runtime state |
| `store` | the local SQLite database — providers, keys, settings, aliases, records (D20, D24) | business logic |

## Open

- What a provider module declares and how it is called — Q4.
- Reliability-aware re-ordering of the chain — Q37.
- The default timeout and whether it is configurable — Q38.
- Where provider key values live and how the module receives them — Q6.
- The exact WIT world and stream shape at the normalized boundary — Q25.
- Whether a caller can pin a provider — Q26.
- The admin API's shape — endpoints, request shapes, port, auth — Q31.
- Boot settings — how the router learns its port and database path — Q32.
- The SQLite schema — Q39.
- The shape of a value a module declares (name, type, required, default) — Q40.
