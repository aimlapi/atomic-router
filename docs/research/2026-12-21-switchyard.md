# Switchyard — the API-format and routing library

*2026-12-21*

## Question

What does NVIDIA NeMo Switchyard actually provide, in what shape, and how does atomic-router
embed it?

## Findings

- Repo: <https://github.com/NVIDIA-NeMo/Switchyard>. **Apache-2.0**, Rust, edition 2024,
  workspace version **0.5.0**. Docs: <https://nvidia-nemo.github.io/Switchyard/>.
- README: *"Switchyard lets LLM applications route traffic across models and providers while
  preserving native OpenAI and Anthropic API compatibility"* — model selection, benchmarking,
  cost/performance optimization.
- Crates on crates.io (checked 2026-12-21):
  - `switchyard-libsy` 0.5.0 (published 2026-12-18, ~10k downloads) — construct the model pool,
    run built-in routing algorithms, implement a custom algorithm, handle requested work
    through the Step stream.
  - `switchyard-protocol` 0.5.0 — normalized conversations, response streams, routed LLM
    clients, decisions, metadata, wire-format identifiers.
  - `switchyard-translation` 0.5.0 — converts requests, responses and streams between
    **OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, Amazon Bedrock Converse**.
- The workspace also ships `switchyard-server` (HTTP server), `switchyard-costs`,
  `switchyard-observability`, `switchyard-runner`, `prefill-router`, FFI/Python/Node bindings,
  a NeMo relay plugin, a soak harness. We can take the crates we need, not the server.
- Routing is a trait/abstraction over a model pool: built-in algorithms plus custom ones,
  driven by a "Step stream" (docs/reference/rust_api.md).

## What it means for atomic-router

- Switchyard is a **library**, exactly as the brief requires: we embed `switchyard-libsy` +
  `switchyard-protocol` + `switchyard-translation` in our own binary and own the listeners,
  provider lifecycle, and policy.
- The hardest commodity work — normalized conversation model, stream translation across four
  wire formats, routing-algorithm plumbing — is not ours to write.
- **Risk: 0.x crate, low downloads, fast-moving API.** Pin an exact version. All Switchyard
  types live behind one adapter module (`translation`) so an upgrade touches one boundary.
- `switchyard-costs` / `switchyard-observability` are candidates for the telemetry surface —
  evaluate when telemetry is designed.
- Open: whether our routing policies (decision models) plug into libsy's custom-algorithm trait
  or sit above it.

## Sources

- <https://github.com/NVIDIA-NeMo/Switchyard> (README, `Cargo.toml`, `docs/reference/rust_api.md`)
- <https://crates.io/crates/switchyard-libsy>, `/switchyard-protocol`, `/switchyard-translation`
