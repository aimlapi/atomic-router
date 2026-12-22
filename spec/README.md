# The spec — layered notes and diagrams

`spec/` describes the system in layers (L0–L4), with Mermaid diagrams. It is **best-effort
documentation, always kept up to date** — not a gate (D51). A change starts wherever the work
is; when it touches a layer described here, update the layer.

## Layers

| Layer | File | Answers |
| --- | --- | --- |
| L0 context | [`L0-context.md`](./L0-context.md) | Who uses the router, what it talks to |
| L1 containers | [`L1-containers.md`](./L1-containers.md) | What runs: the process, its planes, plugins, local state |
| L2 components | [`L2-components.md`](./L2-components.md) | Modules inside the binary, their edges, their invariants |
| L3 flows | [`L3-flows/`](./L3-flows/README.md) | One sequence per flow, step by step |
| L4 tech | [`L4-tech.md`](./L4-tech.md) | Surface table, shapes, storage, versions |

## Rules

1. **Best-effort, always current (D51).** Diagrams are a reading aid: keep them up to date
   with the code and the decisions; they never block a change.
2. **No diagram required.** A layer may be prose, a table, or a Mermaid block; a flow file is
   one `sequenceDiagram` when it helps.
3. **One concern per file**, small enough to review in a diff.
4. **Names are the code's names.** The same word means the same thing at every layer.
5. **Unknowns are written, not omitted.** Write `TBD Q<n>` and add the entry to
   [`open-questions.md`](./open-questions.md).
6. **Every flow is one file** in `L3-flows/`, named for its trigger.

## Glossary

- **Wire format** — an API shape a client or provider speaks natively (OpenAI Chat Completions,
  OpenAI Responses, Anthropic Messages, Bedrock Converse, …).
- **Provider** — an upstream service; reached through a **provider module**.
- **Provider module** — a WebAssembly component that carries the whole connector and declares
  its models and tools.
- **Passthrough** — the router as a transparent pipe: it validates nothing beyond what routing
  needs and returns whatever the provider module answers, error or success (D16).
- **Surface** — a class of agent need: LLM, tools, media, realtime, decision models.
- **Component** — a module inside the `atomic-router` binary (L2).
