# Research

Dated notes. One file per question. Notes are append-only: a newer note supersedes an older
one, the old one stays.

Every note ends with **what it means for atomic-router** and its sources. Research is not
indexed by the ADR index; notes reference ADRs by `D<n>` ID (checked by
`scripts/check-adr-refs.py`). The ADR log is [`../decisions.md`](../decisions.md), with
entries in [`../decisions/`](../decisions/).

| Date | Note | Question |
| --- | --- | --- |
| 2026-12-21 | [switchyard.md](./2026-12-21-switchyard.md) | What does NVIDIA Switchyard give us, and what is its shape? |
| 2026-12-21 | [wasm-provider-runtime.md](./2026-12-21-wasm-provider-runtime.md) | What runtime should host provider modules, and what does the toolchain look like? |
| 2026-12-21 | [llm-router-prior-art.md](./2026-12-21-llm-router-prior-art.md) | What do existing LLM routers do, and where is the gap? |
| 2026-12-21 | [agentic-repo-setup.md](./2026-12-21-agentic-repo-setup.md) | How should a repo be set up for efficient agentic development? |
| 2026-12-21 | [spec-as-diagrams.md](./2026-12-21-spec-as-diagrams.md) | What prior art exists for spec-driven development and diagram-as-spec? |
| 2026-12-21 | [aimlapi-surface-map.md](./2026-12-21-aimlapi-surface-map.md) | What do the five surfaces (LLM, decision, tools, media, realtime) mean — grounded in aimlapi? |
| 2026-12-21 | [tool-search.md](./2026-12-21-tool-search.md) | How does an agent find a tool among billions — full-text + semantic search? |
| 2026-12-21 | [wasm-isolation.md](./2026-12-21-wasm-isolation.md) | What does strong isolation for third-party provider modules mean in Wasmtime? |
| 2026-12-21 | [realtime-in-aimlapi.md](./2026-12-21-realtime-in-aimlapi.md) | How does aimlapi implement realtime — what is the standard protocol? |
| 2026-12-21 | [realtime-translation.md](./2026-12-21-realtime-translation.md) | Is there a Switchyard for realtime? What is the realtime standard? |
| 2026-12-21 | [skills-over-mcp.md](./2026-12-21-skills-over-mcp.md) | Are skills and MCP the same thing — has anyone encoded skills in MCP? |
| 2026-12-23 | [spec-closeout-references.md](./2026-12-23-spec-closeout-references.md) | Which crate versions, MCP revision and decision shape does the closed spec cite? |
| 2026-12-23 | [spec-closeout-additions.md](./2026-12-23-spec-closeout-additions.md) | Which crates, features and toolchain version close the round-2 stack gaps? |
| 2026-12-23 | [guest-toolchain.md](./2026-12-23-guest-toolchain.md) | How do provider modules build with the pinned `cargo-component` / `wit-bindgen` stack? |
| 2026-12-27 | [3d-generation-api.md](./2026-12-27-3d-generation-api.md) | Is there a 3D generation standard, and what should atomic-router ship for 3D? |
