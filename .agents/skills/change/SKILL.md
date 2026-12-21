---
name: change
description: The diagram-first change flow for atomic-router — edit the Mermaid spec diagram of the layer the change touches before any code, get it settled, then implement to match. Use whenever behaviour, a module boundary, a flow, a data shape or technology in atomic-router is about to change.
---

# Change — diagram first

The spec in `spec/` is normative. A change is not ready to implement until its diagram shows
the end state.

## Flow

1. **Classify.** Use the layer table in `spec/README.md`. Name the highest layer the change
   touches: L0 context · L1 containers · L2 components · L3 flow · L4 tech.
2. **Edit the diagram first.** Open `spec/<layer>` (a flow is its own file in `spec/L3-flows/`).
   - Name nodes with the code's names.
   - One concern per diagram; never duplicate a diagram.
   - Needs an answer nobody gave → add a row to `spec/open-questions.md` and run the
     `interview` skill; do not guess. If you must proceed, draw `TBD Q<n>`.
3. **Cascade down.** If the edit changes a lower layer, edit that diagram too, in order.
4. **Stop and confirm.** Show the person the diagram diff. No code until the diagram is settled.
5. **Implement to match.** Every node and edge has code; nothing beyond the diagram does.
6. **Finish.**
   - Update `docs/architecture.md` if the prose now lies.
   - Add an ADR to `docs/decisions.md` if a choice was made (append-only).
   - Add a dated note in `docs/research/` if you had to learn something.
   - Close and open rows in `spec/open-questions.md`.
   - Commit diagram + code + docs together, message naming the layer.

## Checklist

- [ ] The diagram diff exists and came first.
- [ ] Lower layers are consistent with it.
- [ ] No `TBD` left unlisted in `spec/open-questions.md`.
- [ ] ADR written if a decision was made; no old entry edited.
- [ ] `docs/architecture.md` is still true.
