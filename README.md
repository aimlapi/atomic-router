# atomic-router

A local router for everything an agent needs — LLMs, tools, media models, realtime models,
decision models — in one Rust binary, with WebAssembly providers and Switchyard for every API
format.

**Status: P0 skeleton.** The workspace builds: `shared`, `config`, `store` and the
`atomic-router` binary (boot config, SQLite migrations, three listeners answering 404/405).
Provider host, translation, routing, ingress, MCP and control land in P1–P6
([`spec/implementation-plan.md`](./spec/implementation-plan.md)). The gap ledger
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
