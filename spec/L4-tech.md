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

## Surfaces (aimlapi semantics, D11–D12)

| Surface | Wire shape | Mode |
| --- | --- | --- |
| LLM chat | OpenAI Chat Completions · OpenAI Responses · Anthropic Messages (Switchyard) | streaming |
| Decision models | System One: `state` + typed `questions` (a `choice` over options) → `choice`, `confidence` 0–1, `probabilities`; `POST /v1/decisions` | sync |
| Tools | manifest: `id`, function-callable `name`, `description`, `input_schema` (JSON Schema 2020-12), `output_schema?`, `annotations`, `execution: sync\|async`, `pricing` | sync run or async run |
| Media | images (generate/edit), video (submit → poll), audio, TTS, STT, embeddings, OCR | sync or submit → retrieve |
| Realtime | WebSocket in the provider-native protocol (OpenAI Realtime, GPT-Live, Gemini Live) at SDK-derived paths | live session |

## Shapes

| Shape | Definition | Status |
| --- | --- | --- |
| Model id | bare name (e.g. `claude-sonnet-5.5`); one name may be served by several providers | decided (D14) |
| Request validation | none in the router beyond what routing needs (the model name); the provider answers error or success | decided (D16) |
| Admin API | local HTTP surface for every operator action — no CLI | decided (D19); shape open — Q31 |
| Extensibility | only provider modules are wasm; routing, translation, telemetry are built-in | decided (D23) |
| Provider descriptor | models, tools, capabilities, prices (per surface), credentials it needs | open — Q25 |
| Client credentials | any key the client's protocol requires (or a default); no router-issued keys | decided (D15) |
| Discovery | model listing + tool catalog expose ALL accumulated models and tools | decided (D15) |
| LLM call | `LlmRequest` in → `LlmResponseStream` out — Switchyard normalized, mirrored in WIT | decided (D13) |
| Decision call | `state` + typed `questions` in → `choice`, `confidence`, `probabilities` out | decided (D11, D13) |
| Tool run | manifest input in → result or async handle out | decided (D21) |
| Tool resolution | the router executes tool calls in a model response and feeds the results back to the model | decided (D21); mechanics open — Q34 |
| Request record | model, provider, wire format, status, latency, tokens, cost, error — no content; one row per request; read via the admin API | decided (D25) |
| Routing policy | fallback chain across the providers that serve the same model name, **sorted by price by default** (prices come from the provider module), possibly re-ordered when reliability drops; fail over on the first error or timeout, no retries, one configurable default timeout; operator aliases for misnamed models | decided (D18, D22); reliability re-ordering open — Q37; timeout value open — Q38 |
| Provider model table | each provider module defines the table of models it serves | decided (D18) |

## Storage

One local SQLite database holds everything (D20, D24): providers, provider keys and settings
(declared by the modules — D15), aliases, records. Configuration is dynamic — changing a value
in the database hot-swaps it. No config files for configuration; they may only declare defaults.

| What | Where | Status |
| --- | --- | --- |
| Providers · keys · settings · aliases · records | the SQLite database | decided (D20, D24) |
| Boot settings: listen addresses, database path | flags/env | open — Q32 |
| Schema | TBD | open — Q39 |
| A module's declared value (name, type, required, default) | TBD | open — Q40 |

## Stack

| Piece | Choice | Status |
| --- | --- | --- |
| Deployment shape | local daemon, one developer, one machine | decided (D10) |
| Database | SQLite | decided (D24) |
| Language | Rust, edition 2024 | decided (D1) |
| Async runtime | Tokio | tentative |
| HTTP server | Axum over Hyper | tentative |
| Wasm host | `wasmtime` 52 + `wasmtime-wasi` 52 (WASI 0.3 async) | decided (D3) |
| Wasm tooling | `wit-bindgen` 0.64, `cargo-component` 0.21 | decided (D3) |
| Wasm boundary | Switchyard-normalized model mirrored in WIT — no wire formats cross | decided (D13) |
| Formats + routing | `switchyard-libsy` / `-protocol` / `-translation` 0.5.x | decided (D2) |
| Serialization | serde / serde_json | tentative |

Version policy: pin exact `wasmtime` and `switchyard-*` versions; bump deliberately.
