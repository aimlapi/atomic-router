# L4 — Tech and data

Facts the layers above rely on: wire formats, shapes, storage, versions. Status: `decided`
(an ADR exists) · `tentative` (provisional, not yet contentious) · `open` (Q in ledger).

## Wire formats (via Switchyard)

| Format | Inbound (clients) | Outbound (providers) |
| --- | --- | --- |
| OpenAI Chat Completions | yes | yes |
| OpenAI Responses | yes | yes |
| Anthropic Messages | yes | yes |
| Amazon Bedrock Converse | yes | yes |

Source: `switchyard-translation` (research [switchyard](../docs/research/2026-12-21-switchyard.md)).
Whether "bedrock converse" is a client-facing format or only an outbound one is Q8.

## Shapes

| Shape | Definition | Status |
| --- | --- | --- |
| Provider descriptor | wire formats, models, tools, capabilities, prices | open — Q4 |
| Invoke call | request in, stream out, credentials in | open — Q4 |
| Request record | identity, model, provider, format, passthrough/translated, latency, cost | open — Q12 |
| Routing policy | how target is chosen | open — Q2 |

## Storage

| What | Where | Format | Status |
| --- | --- | --- | --- |
| Config | TBD Q13 | TBD Q13 | open |
| Secrets | TBD Q6 | TBD Q6 | open |
| Records | TBD Q12 | TBD Q12 | open |

## Stack

| Piece | Choice | Status |
| --- | --- | --- |
| Deployment shape | local daemon, one developer, one machine | decided (D10) |
| Language | Rust, edition 2024 | decided (D1) |
| Async runtime | Tokio | tentative |
| HTTP server | Axum over Hyper | tentative |
| Wasm host | `wasmtime` 52 + `wasmtime-wasi` 52 (WASI 0.3 async) | decided (D3) |
| Wasm tooling | `wit-bindgen` 0.64, `cargo-component` 0.21 | decided (D3) |
| Formats + routing | `switchyard-libsy` / `-protocol` / `-translation` 0.5.x | decided (D2) |
| Serialization | serde / serde_json | tentative |

Version policy: pin exact `wasmtime` and `switchyard-*` versions; bump deliberately.
