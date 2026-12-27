# The spec — layered notes and diagrams

`spec/` holds the canonical contract and data-shape files (`provider-contract.md`,
`data-shapes.md`, `security.md`, `implementation-plan.md`, `glossary.md`) and the layered
notes with Mermaid diagrams (L0–L4, flows) that refer to them. The shape files are the
record; the layered notes and diagrams are **best-effort documentation, always kept up to
date** — not a gate (D51). A change starts wherever the work is; when it touches a layer
described here, update the layer.

## Layers and contracts

| File | Answers |
| --- | --- |
| [`L0-context.md`](./L0-context.md) | Who uses the router, what it talks to |
| [`L1-containers.md`](./L1-containers.md) | What runs: the process, its planes, plugins, local state |
| [`L2-components.md`](./L2-components.md) | Modules inside the binary, their edges, their invariants |
| [`L3-flows/`](./L3-flows/README.md) | One sequence per flow, step by step |
| [`L4-tech.md`](./L4-tech.md) | Wire formats, surfaces, routes, stack, versions |
| [`provider-contract.md`](./provider-contract.md) | The WIT world, descriptor and normalized payloads (D57, D58) |
| [`data-shapes.md`](./data-shapes.md) | SQLite DDL, boot config, admin ops, errors, MCP, pricing, defaults |
| [`security.md`](./security.md) | Threat model and security posture (D69) |
| [`implementation-plan.md`](./implementation-plan.md) | Workspace, phases, test plan, verification (D78) |
| [`glossary.md`](./glossary.md) | The code's names (D54) |
| [`open-questions.md`](./open-questions.md) | The gap ledger — closed 2026-12-23 (Q1–Q80 answered), Q81–Q87 answered 2026-12-24; 2026-12-27 state: Q88–Q91 are open v0.5 follow-ups |

## Rules

1. **Best-effort, always current (D51).** Diagrams are a reading aid: keep them up to date
   with the code and the decisions; they never block a change.
2. **No diagram required.** A layer may be prose, a table, or a Mermaid block; a flow file is
   one `sequenceDiagram` when it helps.
3. **One concern per file**, small enough to review in a diff.
4. **Names are the code's names (D54).** The same word means the same thing at every layer;
   see [`glossary.md`](./glossary.md).
5. **Unknowns are written, not omitted.** Write `TBD Q<n>` and add the entry to
   [`open-questions.md`](./open-questions.md); never leave one open silently.
6. **Every flow is one file** in `L3-flows/`, named for its trigger.

## Glossary

Moved to [`glossary.md`](./glossary.md) (D54). Core terms: **wire format**, **surface**,
**provider module** (= plugin), **provider**, **descriptor**, **manifest**, **normalized
model**, **fallback chain**, **commit point**, **request record**.
