# L2 — Components

The modules inside the `atomic-router` binary, their edges, and the invariants between them.
C4 *component* level.

```mermaid
flowchart LR
    ingress["ingress<br/>listeners · client auth<br/>wire-format detection"]
    routing["routing<br/>target selection · policy"]
    translation["translation<br/>Switchyard adapter<br/>owns all Switchyard types"]
    provider_host["provider_host<br/>Wasmtime · calls · streams<br/>owns all Wasmtime types"]
    catalog["catalog<br/>models · tools · capabilities · prices"]
    control["control<br/>CLI · admin API"]
    config["config<br/>load · validate"]
    store[("store<br/>local persistence")]
    telemetry["telemetry<br/>records · cost · traces"]

    ingress -->|"ask target"| routing
    ingress -->|"passthrough bytes"| provider_host
    ingress -->|"cross-format"| translation
    translation --> provider_host
    routing -->|"reads facts"| catalog
    routing -->|"judge (decision model)"| provider_host
    provider_host -->|"descriptors"| catalog
    provider_host -->|"invoke · stream"| modules["provider modules"]
    control -->|"load · unload · configure"| provider_host
    control --> catalog
    control --> config
    config --> store
    ingress --> telemetry
    provider_host --> telemetry
```

## Invariants

1. **Only `translation` imports Switchyard.** Upgrading Switchyard touches one module (D2).
2. **Only `provider_host` imports Wasmtime.** No wasm type crosses into the data plane (D3).
3. **`routing` is policy, not transport.** It reads `catalog` facts, and when a policy names a
   decision model it asks `provider_host` to judge; it never sees bytes or wire formats.
4. **Passthrough never enters `translation`.** The fast path does not parse the body (D4).
5. **Every request is recorded by `telemetry`**, passthrough included.
6. **`control` is the only writer of configuration**; `config` only loads and validates.

## Components

| Component | Owns | Never does |
| --- | --- | --- |
| `ingress` | client listeners, client auth, wire-format detection, request identity | provider calls, translation, policy |
| `routing` | target selection per policy; asks a decision model to judge a bucket | bytes, formats |
| `translation` | Switchyard types; request and stream conversion between wire formats | network, policy, wasm |
| `provider_host` | wasm lifecycle, calls, streams, timeouts | API-format parsing, policy |
| `catalog` | union of models, tools, capabilities, prices declared by providers | serving requests |
| `control` | operator operations: providers, config, catalog, records | the data path |
| `telemetry` | request records, cost, traces | blocking a request |
| `config` | loading and validating configuration | owning runtime state |
| `store` | local persistence | business logic |

## Open

- What a provider module declares and how it is called — Q4.
- The shape of a judged policy — buckets, confidence floor, default bucket — Q24.
- Whether `ingress` exposes the router's own auth scheme or just forwards client keys — Q14.
