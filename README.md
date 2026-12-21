# atomic-router

A local router for everything an agent needs — LLMs, tools, media models, realtime models,
decision models — in one Rust binary, with WebAssembly providers and Switchyard for every API
format.

**Status: design. Docs-first, no code yet.** The design is intentionally incomplete; gaps are
tracked in [`spec/open-questions.md`](./spec/open-questions.md) and closed by interview.

## Read in this order

1. [`docs/vision.md`](./docs/vision.md) — the target picture and why it exists.
2. [`spec/README.md`](./spec/README.md) — the spec: layered Mermaid diagrams. **Source of truth.**
3. [`docs/architecture.md`](./docs/architecture.md) — the design in prose; links to the spec.
4. [`docs/decisions.md`](./docs/decisions.md) — the ADR log.
5. [`docs/research/`](./docs/research/README.md) — dated research notes.

## The rule

Any change starts by editing the right diagram in [`spec/`](./spec/README.md). Only when the
diagram shows the end state is code written. See [`AGENTS.md`](./AGENTS.md).
