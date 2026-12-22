# Skills over MCP — has anyone encoded knowledge (prompts) in MCP?

*2026-12-21*

## Question

The router should be a skill store: the same way it has tools for everything, it can have
skills (prompts) for everything — its own and its providers'. Are skills and MCP tools the
same thing, and has anyone already encoded knowledge/prompts in MCP?

## Findings

- **Yes — there is an official MCP extension for Agent Skills.** **SEP-2640, Skills
  Extension, Final** (April 2026), extension id **`io.modelcontextprotocol/skills`**;
  spec in `github.com/modelcontextprotocol/ext-skills`; protocol revision 2026-07-28+.
- A skill is the standard **Agent Skills** directory (`agentskills.io`): a `SKILL.md` with
  YAML frontmatter (`name`, `description`, optional `license`, `compatibility`, `metadata`,
  `allowed-tools`) plus markdown body, and optional supporting files.
- Over MCP the server declares the `resources` capability **and** the extension; it then
  implements **`skills/list`** (paginated, cacheable — `uri`, `frontmatter`, file manifest
  with `digest`/`size`, `ttlMs`) and **`skills/get`**; skill files are read with
  **`resources/read`** (URIs like `skill://code-review/SKILL.md`); optional
  `directoryRead` adds `resources/directory/read`.
- **Progressive disclosure is the point**: advertise name+description (~100 tokens), load the
  body when a task matches, read supporting files only on demand — the same pattern Agent
  Skills use locally. Clients may expose `load_skill` / `read_skill_resource` tools.
- Implementation status (late 2026): the spec is final; SDK and host support are still
  landing; Microsoft's Agent Framework already discovers skills from servers advertising the
  extension.
- MCP itself also has a `prompts` primitive (`prompts/list`, `prompts/get` — reusable prompt
  templates). The Skills extension is the richer, Agent Skills–compatible route.

## What it means for atomic-router

- The router can be a **skill store** without inventing a format: serve Agent Skills over
  the MCP Skills extension — `skills/list` + `resources/read`, `skill://…` URIs.
- Both the router's own bundled skills and skills bundled by provider plugins use the same
  format and the same MCP surface (D41).
- Skills stay portable: they live outside the agent, in the router, and any MCP client that
  supports the extension can read them.

## Sources

- <https://modelcontextprotocol.io/extensions/skills/overview>
- <https://github.com/modelcontextprotocol/ext-skills>, <https://modelcontextprotocol.io/seps/2640-skills-extension>
- <https://agentskills.io/specification>
- <https://learn.microsoft.com/en-us/agent-framework/agents/skills>
