---
name: interview
description: Close the spec's gaps by interviewing the person — one question per turn, always the least-specified, highest-blast-radius open question from spec/open-questions.md, with each answer recorded into the docs immediately. Use when the person says "interview me", "ask me questions", "close the gaps", "what is still unknown", or before designing or implementing an underspecified part of atomic-router.
---

# Interview — close the spec's gaps

One question per message. Never a list. The person answers; you record the answer; then the
next question. Repeat until no gaps remain or the person stops.

## 1. Pick the question

1. Read `spec/open-questions.md`, the docs it points at (`docs/architecture.md`, `spec/`),
   and the ADR index `docs/decisions.md` plus its cluster files under `docs/decisions/`.
2. Cross out anything already answered anywhere in `spec/` or `docs/` — check before asking.
3. Rank by **least specified × largest blast radius**:
   - **Blast radius** — how many other open rows, layers and decisions the answer moves.
     A question that can move L0–L2 beats one that only moves L3–L4.
   - **Least specified** — no answer, no default, no nearby decision. Prefer questions other
     open questions depend on.
4. If the ledger has gone stale (new gaps, a shifted picture), fix the ledger first — add or
   reorder rows — then pick.

## 2. Ask

- Mark the row `asked` in `spec/open-questions.md`.
- Ask exactly **one** question. 1–3 sentences on why it matters; 2–4 concrete options where
  they exist; "or something else".
- No bundled sub-questions. If you write "and also", split it and ask the rest later.
- Short enough to answer in a line or two. Never guess the answer into the spec first.

## 3. Record the answer — same turn, before the next question

1. Mark the row `answered` and note where the answer landed.
2. Record the answer where it belongs: append an ADR if it is a decision, and update the docs
   it touches (`docs/architecture.md`, `docs/vision.md`, the `spec/` layer, a diagram when one
   exists). Follow the `change` skill's rules — names are stable, `TBD Q<n>` for what is still
   open.
3. Add an ADR to the owning cluster file under `docs/decisions/` when the answer is a real
   decision (a choice with a cost), with the next free `D<n>`; regenerate `docs/decisions.md`
   with `scripts/gen-adr-index.py`. Append only — never edit an old entry.
4. Fix prose in `docs/vision.md`, `docs/architecture.md`, `spec/L4-tech.md` if it now lies.
5. Add rows to `spec/open-questions.md` for any new gaps the answer opened.
6. Commit: `spec: <ID> <short answer>`.

## 4. Stop

- No `open` rows left → say so and summarize what was decided.
- Or the person says stop.

## Never

- Never ask more than one question per turn.
- Never ask what a doc, decision or research note already answers.
- Never leave an answer only in chat — if it is not in `spec/`, it did not happen.
