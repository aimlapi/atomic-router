# Setting up a repo for efficient agentic development

*2026-12-21*

## Question

How should a repository be initialized so coding agents (Claude Code, Codex, Cursor, Freehand)
work in it efficiently — instruction files, skills, docs layout?

## Findings

- **AGENTS.md is the shared standard** (<https://agents.md/>): one `AGENTS.md` at repo root,
  read by many agents; the file tells the agent how to build, test and respect the repo.
- **Context files are not free.** arXiv **2602.11988**, *"Evaluating AGENTS.md: Are
  Repository-Level Context Files Helpful for Coding Agents?"* (Feb 2026): context files did
  **not** generally improve task success while **increasing inference cost by >20%** on
  average — across LLMs, agents, and both LLM-generated and developer-written files.
  Instructions in the file *are* well followed; **repository overviews are not helpful**.
  Conclusion: use them for non-standard coding practices; justify the rest.
- **Claude Code + AGENTS.md** (<https://code.claude.com/docs/en/memory>): if both `AGENTS.md`
  and `CLAUDE.md` exist, Claude reads **only** `CLAUDE.md`; if `CLAUDE.md` imports `AGENTS.md`
  (`@AGENTS.md`), Claude reads the import. → `CLAUDE.md` is a one-line pointer.
- **Claude Code best practices** (<https://code.claude.com/docs/en/best-practices>): *keep
  CLAUDE.md short* (it loads every session); the *interview pattern* — "Interview me until
  you could write the spec, then write it to SPEC.md"; give the agent a check to run.
- **Skills = progressive disclosure** (<https://agentskills.io/specification>): a directory
  with `SKILL.md`; YAML frontmatter requires `name` (≤64 chars, lowercase-hyphen, matches
  folder) and `description` (≤1024 chars, says what and when); optional `scripts/`,
  `references/`, `assets/`. Metadata (~100 tokens) loads at start; the body loads when the
  skill is invoked; files on demand.
- **Where skills live**: Claude Code loads project skills from `.claude/skills/<name>/SKILL.md`
  (<https://code.claude.com/docs/en/skills>); Cursor reads `.agents/skills/` and
  `.cursor/skills/` (<https://cursor.com/docs/skills>); Codex and Copilot also read
  `.agents/skills/`. `.agents/skills/` is the shared location; Claude Code also accepts a
  symlinked skill folder.
- **HumanLayer, "Writing a good CLAUDE.md"** (<https://www.hlyr.dev/blog/writing-a-good-claude-md>):
  LLMs are stateless; CLAUDE.md is the only file in every conversation; don't dump the docs —
  universal instructions, push specifics into skills. **groff.dev** (Feb 2026): the 3-tier
  architecture — root CLAUDE.md, task-specific skills, guides via progressive disclosure.
  **CircleCI** (<https://circleci.com/blog/agents-md-vs-skills/>): concise AGENTS.md for
  always-on rules, skills for on-demand workflows.
- Spec-driven development context: <https://github.com/github/spec-kit>,
  <https://martinfowler.com/articles/exploring-gen-ai/sdd-3-tools.html>.

## What it means for atomic-router

1. **`AGENTS.md` = always-on rules only** — how to change this repo, where things live, the
   non-negotiables, commands. No repository tour, no restating docs. Short enough to stay
   cheap in every session.
2. **`CLAUDE.md` = `@AGENTS.md` + nothing else** (Claude reads only CLAUDE.md when both exist).
3. **Depth lives in `docs/` and `spec/`, loaded on demand** — prose docs are linked, never
   inlined into AGENTS.md.
4. **Workflows are skills**, canonical in `.agents/skills/<name>/SKILL.md`, with
   `.claude/skills/<name>` symlinked to them so Claude Code loads the same files.
5. **Two skills to start**: `interview` (close spec gaps, one question per turn) and `change`
   (diagram-first change flow).
6. **A "commands" section in AGENTS.md** that grows as code appears — the verification loop.

## Sources

- <https://agents.md/>
- <https://arxiv.org/abs/2602.11988>
- <https://code.claude.com/docs/en/memory>, <https://code.claude.com/docs/en/skills>,
  <https://code.claude.com/docs/en/best-practices>
- <https://agentskills.io/specification>, <https://cursor.com/docs/skills>
- <https://www.hlyr.dev/blog/writing-a-good-claude-md>,
  <https://www.groff.dev/blog/implementing-claude-md-agent-skills>,
  <https://circleci.com/blog/agents-md-vs-skills/>
- <https://martinfowler.com/articles/exploring-gen-ai/sdd-3-tools.html>
