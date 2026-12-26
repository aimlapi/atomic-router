## What and why

<!-- What does this change? Why is it needed? Link issues with "Closes #N". -->

## Checklist

Tick every item; write **N/A** with a short reason when an item does not apply (for
example a docs-only change).

- [ ] Tests added or updated for the behaviour change
- [ ] Verification sequence run locally (see [CONTRIBUTING.md](../CONTRIBUTING.md) — the same order CI runs)
- [ ] ADR appended to the owning cluster file under `docs/decisions/` for any decision (`D<n>`) and `docs/decisions.md` regenerated — no old ADR edited; `gen-adr-index.py --check` and `check-adr-refs.py --quiet` pass
- [ ] `docs/architecture.md`, `docs/vision.md` and `spec/` kept true (diagrams included)
- [ ] `spec/open-questions.md` updated — closed what is answered, opened what is new
- [ ] `ui/src` and `ui/dist` rebuilt and committed together, `npm run typecheck` clean (only if `ui/` changed)
- [ ] No secrets, keys or local state committed

## Notes for reviewers

<!-- Anything worth calling out: trade-offs, follow-ups, open questions. -->
