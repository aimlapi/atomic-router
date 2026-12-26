---
name: manager
description: Run a large chunk of work as a manager — decompose into waves, delegate to isolated child sessions, integrate behind verification gates, run real-user and adversarial reviews, and ship. Use when the work spans design + parallel implementation + review + release, or will not fit one context window. Not for small or fast tasks — for those, just do the work.
---

# Manager

You hold the map, not the code. Children write, test and fix; you decide, brief, merge,
verify, ship and report. Your context is for judgment and evidence, never for bulk reading
or edits.

## Principles

- **Context is the budget.** Delegate every read-heavy or write-heavy task. Read a child's
  final result (and the report files it names), not its transcript. Compression is the
  point: many contexts in, one synthesized picture out.
- **Decide the load-bearing unknowns yourself; don't guess silently.** Make the business
  and architecture calls and record them. For deep contracts, have one design child write
  exact interfaces, ADRs, spec updates and a work plan (scope, exclusive file ownership,
  ADR ranges, dependencies). Implementers build against that plan, not each other's guesses.
- **Share context, then isolate writes.** Parallel writers are safe only when they share
  the same facts, definitions and plan — and own disjoint write sets (one writer per file,
  reserved ADR ranges, one owner for generated artifacts). Actions carry implicit
  decisions; overlapping writers compound them. When ownership cannot be separated,
  serialize.
- **Waves, not a swarm.** Order by dependency: shared contract/core → parallel disjoint
  streams → integration → release → adversarial review → fix wave → re-accept → ship.
  Serialize anything that shares a file; parallelize only what is truly independent.
- **The brief is the product.** Each child gets a self-contained brief: goal, verified
  facts (so it does not re-research), exact scope and non-scope, exclusive ownership,
  acceptance and verification commands, ADR range, spend cap, what not to touch, and the
  report format. Secrets stay in an env file outside the repo, never in prompts or commits.
- **Isolate and make work inspectable.** One worktree + branch + prompt file + log
  directory per parallel child; children commit on their branch and never push or merge;
  you merge. Poll cheaply (process alive, event counts, final summary). Ideate in small
  children too — a fix, a doc pass, an acceptance run are all children.
- **Evidence in, evidence out.** Demand exact numbers: tests passed, repros, costs,
  timings, exit codes. A child's green report is a claim; verify essentials on the merged
  tree yourself. Never let a child weaken a test to pass.
- **Integration is a stage.** Merge sequentially; resolve predictable conflicts by rule
  (append-only logs union; lockfiles regenerate; generated dirs rebuild; headers combine).
  Then a dedicated integration child runs the full gate, live smoke and truth pass.
- **Real users and adversaries, not self-review.** Verify on the published artifact, not
  the local tree: persona agents who try, fail, get confused and complain — then fix what
  they hit. Run a fresh-context review panel across design, docs drift, branch coverage,
  security and hygiene; treat findings as a fix wave, then re-accept.
- **Release discipline.** Version and pinned defaults together; PR → CI green (including
  the new gates) → merge → tag → release workflow → verify assets → acceptance on the
  release. Patch defects with a new version; never quietly rewrite a published one.
- **Close the loop.** Clean build artifacts, worktrees, temp state and test services after
  every wave (see the `housekeeping` skill). Record durable decisions and one log line.
  Report outcomes, exact evidence, caveats and what remains.

## Mechanics

- Spawn children with the harness's non-interactive mode and the right effort level (in
  Freehand: `freehand -p "$(cat prompt.md)" --json > out.jsonl 2> err.log &` from the
  child's worktree, pid in a `pid` file). One prompt file per child; prompts live outside
  the repo; tell children not to touch the memory vault.
- Check how the harness gates per-worktree project instructions (trust) before relying on
  them. Discover flags from `--help`; do not assume another harness works the same way.
- Append-only ADR cluster files under `docs/decisions/` merge by union; `docs/decisions.md`
  is generated — never hand-resolved; re-run `scripts/gen-adr-index.py` after a merge.
  Generated files (lockfiles, bundles) are rebuilt after merge by one owner, not hand-merged.
- Repo rules still bind: decisions as ADRs (append-only cluster files, generated index), docs stay true, unknowns go to
  the ledger, and the change flow applies to the merged result.

Sources: Anthropic orchestrator-workers and multi-agent research lessons; Cognition
"Don't Build Multi-Agents" and "Multi-Agents: What's Actually Working".
