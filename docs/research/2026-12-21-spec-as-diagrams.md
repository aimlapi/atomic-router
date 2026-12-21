# Spec-driven development, with diagrams as the spec

*2026-12-21*

## Question

The project wants spec-driven development where the spec is Mermaid diagrams of the program's
layers, and every change starts by editing the appropriate diagram. What prior art and what
conventions support this?

## Findings

- **The SDD landscape is markdown-heavy.** GitHub Spec Kit (`github/spec-kit`) runs
  spec → plan → tasks, producing walls of markdown; Kiro writes `requirements.md` /
  `design.md` / `tasks.md`; Tessl similar. Birgitta Böckeler (Thoughtworks), after trying Kiro,
  Spec Kit and Tessl: *"I'd rather review code than all these markdown files."* (quoted in the
  article below).
- **Diagrams as the reviewable core of a spec** — *"Diagrams in Spec-Driven Development: See
  What AI Builds"* (2026-10-29, <https://www.jpmti2016.com/articles/diagrams-in-spec-driven-development>):
  every spec carries a diagram and the diagram is the first thing reviewed. A picture is
  faster to check than a page of markdown.
- **C4 model** (<https://c4model.com/diagrams>): static structure at zoom levels —
  **context** (system + external actors/systems) → **container** (runnable/deployable units) →
  **component** (internals of a container) → **code**; plus **dynamic** (flows) and
  deployment diagrams. Levels are zooms of the same model, not different models.
- **Mermaid renders this** (<https://mermaid.js.org/syntax/c4.html>): `C4Context`,
  `C4Container`, `C4Component`, `C4Dynamic`, plus `sequenceDiagram` and `flowchart` — all text,
  all diffable, all renderable on GitHub.
- **Diagrams are a precision tool**: an edge or boundary you cannot draw is a decision you
  have not made. Ambiguity shows up visually, before code exists.

## What it means for atomic-router

- Adopt a **layered diagram spec** in `spec/`, mapping C4 levels onto files:
  **L0 context** → **L1 containers** → **L2 components** → **L3 flows** (sequenceDiagram per
  flow) → **L4 tech/data** (formats, shapes, versions).
- The diagram is normative; prose in a spec file is annotation around it. `docs/architecture.md`
  is narrative that links to the diagrams — copies never override them.
- **Edit-first rule**: every change edits the diagram of the layer it touches before any code.
  A change whose diagram does not exist starts by drawing it.
- Unknowns are drawn (`TBD`) and tracked in `spec/open-questions.md` — never omitted from the
  picture.
- Use plain `flowchart` for static layers (more portable, easier to edit than the C4
  diagrams) and `sequenceDiagram` for flows; keep each diagram small and single-purpose.

## Sources

- <https://github.com/github/spec-kit>
- <https://martinfowler.com/articles/exploring-gen-ai/sdd-3-tools.html>
- <https://www.jpmti2016.com/articles/diagrams-in-spec-driven-development>
- <https://c4model.com/diagrams>
- <https://mermaid.js.org/syntax/c4.html>
