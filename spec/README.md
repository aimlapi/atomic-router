# The spec

**The spec is a set of Mermaid diagrams, one file per layer. The diagram is the contract.**

A change is not ready to implement until the diagram of the layer it touches shows the end
state. Code follows the diagram. See [`AGENTS.md`](../AGENTS.md) and the `change` skill.

## Layers

| Layer | File | Answers | Edit this first when… |
| --- | --- | --- | --- |
| L0 context | [`L0-context.md`](./L0-context.md) | Who uses the router, what it talks to | an actor, external system, or the system boundary changes |
| L1 containers | [`L1-containers.md`](./L1-containers.md) | What runs: process, planes, wasm modules, state | a runtime piece is added or removed (listener, module kind, storage) |
| L2 components | [`L2-components.md`](./L2-components.md) | Modules inside the binary, their edges, their invariants | a module appears/disappears or ownership of a concern moves |
| L3 flows | [`L3-flows/`](./L3-flows/README.md) | One sequence per flow, step by step | the behaviour of a request or operation changes |
| L4 tech | [`L4-tech.md`](./L4-tech.md) | Wire formats, data shapes, storage, versions | a type, format, storage or technology choice changes |

A change touches the **highest** layer it affects first (L0 before L1 before L2 before L3
before L4), then the lower ones.

## Rules

1. **Diagram first.** No code change without the diagram edit that defines it.
2. **The diagram is normative.** Prose in a spec file is annotation around the diagram.
   `docs/architecture.md` explains, it never overrides.
3. **One concern per diagram, one Mermaid block per file.** Small enough to review in a diff.
4. **Names are the code's names.** A node label is a module/crate/service name; the same word
   means the same thing at every layer.
5. **Unknowns are drawn, not omitted.** Write `TBD Q<n>` in the diagram and add the entry to
   [`open-questions.md`](./open-questions.md). An unknown you hide is a bug.
6. **Every flow is one file** in `L3-flows/`, named for its trigger.

## Process

```
change idea → pick layer (table above) → edit diagram → (unknown? ask → Q in ledger → answer)
           → edit lower layers if affected → implement to match the diagram
           → update docs/architecture.md if it now lies → ADR in docs/decisions.md if a choice was made
```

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
