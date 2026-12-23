# atomic-router

A local router for everything an agent needs — LLMs, tools, media models, realtime models,
decision models — in one Rust binary, with WebAssembly providers and Switchyard for every API
format.

**Status: implemented (P0–P6).** The 20-crate workspace ships the boot binary
(`atomic-router`), provider host with the wasm guest SDK and test plugin, translation
(Switchyard), routing, catalog, ingress (chat, decisions, embeddings, audio, realtime), MCP
server (`rmcp`), admin REST/MCP (19 operations), telemetry, retention prune and the
conformance kit ([`spec/implementation-plan.md`](./spec/implementation-plan.md)).

```sh
cargo build --release --target wasm32-wasip2 -p atomic-router-test-plugin
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-aimlapi
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-openrouter
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-fal
cargo build --release --target wasm32-wasip2 -p atomic-router-provider-monid
cargo run -p atomic-router -- --config ~/.atomic-router/config.toml
```

`--config` is optional (default `~/.atomic-router/config.toml`); the first boot writes the
default config and creates `admin.token` in the managed directory. The full verification
order is in [`AGENTS.md`](./AGENTS.md). The gap ledger
[`spec/open-questions.md`](./spec/open-questions.md) is closed (Q1–Q80 answered); new gaps
there get the next number.

## Read in this order

1. [`docs/vision.md`](./docs/vision.md) — the target picture and why it exists.
2. [`docs/architecture.md`](./docs/architecture.md) — the consolidated architecture.
3. [`docs/decisions.md`](./docs/decisions.md) — the ADR log.
4. [`docs/research/`](./docs/research/README.md) — dated research notes.
5. [`spec/README.md`](./spec/README.md) — the layered spec and diagrams (best-effort, kept up to date), with the contract and data shapes: [`spec/provider-contract.md`](./spec/provider-contract.md), [`spec/data-shapes.md`](./spec/data-shapes.md), [`spec/implementation-plan.md`](./spec/implementation-plan.md).

## How changes work

Docs live with the code: decisions go to the ADR log, unknowns go to the gap ledger, and the
docs and diagrams are kept true as the work happens. See [`AGENTS.md`](./AGENTS.md).
