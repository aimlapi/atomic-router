# atomic-router — agent instructions

Always-on rules for any agent working in this repo. Depth lives behind the links, not here.

## The rule above all

**Diagram first.** The spec is the Mermaid diagrams in `spec/`. Every change starts by editing
the diagram of the layer it touches; code follows the diagram. No behaviour that is not drawn
in `spec/`.

## Non-negotiables

1. **The diagram is normative.** `spec/` overrides `docs/architecture.md` prose. If the prose
   lies, fix the prose.
2. **Unknowns are drawn.** Write `TBD Q<n>` in the diagram and add a row to
   `spec/open-questions.md`. Never guess silently.
3. **Append, never rewrite.** ADRs (`docs/decisions.md`) and research notes (`docs/research/`)
   are append-only: supersede with a new entry, never edit the old one.
4. **Names are the code's names.** Diagram node labels match module names; the same word means
   the same thing at every layer.
5. **Dense and factual.** No marketing tone, no filler.
6. **Ask, don't assume.** When the spec is silent on something load-bearing, use the
   `interview` skill — one question at a time.

## Where things are

| Path | What |
| --- | --- |
| `spec/` | The spec: layered Mermaid diagrams. **Source of truth.** Start at `spec/README.md`. |
| `spec/open-questions.md` | Gap ledger — every undecided point, numbered `Q<n>`. |
| `docs/vision.md` | Target picture — why this exists. |
| `docs/architecture.md` | Design in prose; links to `spec/`. |
| `docs/decisions.md` | ADR log, append-only (`D1`, `D2`, …). |
| `docs/research/` | Dated research notes; `README.md` is the index. |
| `.agents/skills/` | Repo skills (canonical); symlinked from `.claude/skills/`. |
| `.agents/skills/interview/SKILL.md` | Gap interview flow. |
| `.agents/skills/change/SKILL.md` | Diagram-first change flow. |

## Change flow (short form)

1. Pick the layer the change touches (`spec/README.md` table) and edit that diagram first.
2. Blocked by a question: add it to `spec/open-questions.md` and ask the person.
3. Implement to match the diagram.
4. Fix `docs/architecture.md`; add an ADR if you made a decision; update the ledger.

Full flow: `.agents/skills/change/SKILL.md`.

## Commands

No code yet — the repo is docs-first. When crates exist, put `cargo check`, `cargo test` and
the exact verification command here. Never invent a command that does not run.

## Do not

- Do not implement before the diagram is edited.
- Do not edit an existing ADR or research note — add a new one.
- Do not put repo tours or restated docs in this file; link instead.
