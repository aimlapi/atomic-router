---
name: change
description: The change flow for atomic-router — make the change, record the decision as an ADR, keep the docs and best-effort diagrams true, update the gap ledger. Use whenever behaviour, a module boundary, a flow, a data shape or technology in atomic-router is about to change.
---

# Change

Docs live with the code. The layered diagrams in `spec/` are best-effort documentation, kept
up to date (D51) — not a gate.

## Flow

1. **Do the work.** Implement the change.
2. **Record the decision.** If you chose something (a trade-off, a new rule, a new shape),
   append an ADR to the owning cluster file under `docs/decisions/` with the next free
   `D<n>` — never edit an old entry. Regenerate the index with `scripts/gen-adr-index.py`.
3. **Keep the docs true.** If `docs/architecture.md`, `docs/vision.md` or `spec/` now lies, fix
   it in the same change. `spec/` layers (L0 context → L1 containers → L2 components → L3
   flows → L4 tech) and their Mermaid diagrams are a reading aid, kept current.
4. **Blocked by an unknown.** Add a row to `spec/open-questions.md` and run the `interview`
   skill; do not guess. Write `TBD Q<n>` where the docs would have said something.
5. **Ledger.** Close what this change answers; add what it opens.
6. **Commit** code + docs together, message naming the area.

## Checklist

- [ ] ADR written in the owning cluster file under `docs/decisions/` if a decision was made;
      no old entry edited; `docs/decisions.md` regenerated.
- [ ] `python3 scripts/gen-adr-index.py --check` and `python3 scripts/check-adr-refs.py --quiet` pass.
- [ ] `docs/architecture.md` and `docs/vision.md` still true.
- [ ] `spec/` layers / diagrams kept in step with the change (best-effort).
- [ ] `spec/open-questions.md` updated.
- [ ] Clean up: build artifacts, temp state and test services — housekeeping skill.
