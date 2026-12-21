# L2 — Components

The modules inside the `atomic-router` binary, their edges, and the invariants between them.
C4 *component* level.

```mermaid
flowchart LR
    ingress["ingress<br/>listeners · wire-format detection<br/>any key accepted (D15)"]
    routing["routing<br/>target selection · policy"]
    translation["translation<br/>wire format ↔ normalized<br/>Switchyard codecs"]
    provider_host["provider_host<br/>Wasmtime · normalized boundary<br/>calls · streams"]
    catalog["catalog<br/>models by name → providers<br/>tools · capabilities · prices"]
    control["control<br/>CLI · admin API"]
    config["config<br/>load · validate"]
    store[("store<br/>local persistence")]
    telemetry["telemetry<br/>records · cost · traces"]

    ingress -->|"ask target"| routing
    ingress -->|"normalized request"| provider_host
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

1. **Only `translation` imports Switchyard.** It decodes client wire formats into the
   normalized model and encodes normalized streams back (D2). The wasm boundary mirrors that
   model in WIT (D13); no Switchyard type crosses into a provider module.
2. **Only `provider_host` imports Wasmtime.** No wasm type crosses into the data plane (D3).
3. **`routing` is policy, not transport.** It reads `catalog` facts, and when a policy names a
   decision model it asks `provider_host` to judge; it never sees bytes or wire formats.
4. **No wire format crosses the wasm boundary.** A provider module receives a normalized
   request and returns a normalized stream (D13).
5. **Every request is recorded by `telemetry`** — passthrough included.
6. **`control` is the only writer of configuration**; `config` only loads and validates.
7. **The router is transparent.** It checks nothing it does not need to route, rewrites
   nothing, and returns the provider module's answer — error or success — as it is (D16).

## Components

| Component | Owns | Never does |
| --- | --- | --- |
| `ingress` | client listeners, wire-format detection, request identity; accepts any key (D15) | provider calls, translation, policy, validation |
| `routing` | picks the provider that serves the named model; asks a decision model to judge a bucket | bytes, formats |
| `translation` | Switchyard codecs: client wire format ↔ normalized request/stream | network, policy, wasm |
| `provider_host` | wasm lifecycle, normalized calls, streams, timeouts | wire formats, policy |
| `catalog` | models by bare name, each with the providers that serve it; tools, capabilities, prices; exposed whole to clients (D15) | serving requests |
| `control` | operator operations: providers, config, catalog, records | the data path |
| `telemetry` | request records, cost, traces | blocking a request |
| `config` | loading and validating configuration | owning runtime state |
| `store` | local persistence | business logic |

## Open

- What a provider module declares and how it is called — Q4.
- The shape of a judged policy — buckets, confidence floor, default bucket — Q24.
- Where provider key values live and how the module receives them — Q6.
- The exact WIT world and stream shape at the normalized boundary — Q25.
- How a bare name matches across providers, and whether a caller can pin a provider — Q26.
- How a client asks for judged routing — Q27.
