# Flow — Skills over MCP (the router as a skill store, D41, D47, D65)

- **Trigger.** An MCP client reads the server `instructions`, then asks for the skills.
- **Preconditions.** The MCP server declares the `resources` capability and the
  `io.modelcontextprotocol/skills` extension (SEP-2640).

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent (MCP client)
    participant M as mcp
    participant Cat as catalog

    A->>M: initialize — reads server instructions (D47)
    A->>M: skills/list
    M->>M: bundled skills (router, embedded in the binary, D104)
    M->>Cat: plugin skills (skills table)
    Cat-->>M: names, descriptions, skill files
    M-->>A: skills list — Skill {uri: skill://<owner>/<skill>/SKILL.md, frontmatter, resources}
    A->>M: skills/get({"uri":"skill://<owner>/<skill>/SKILL.md"}) or skill://<skill>/SKILL.md
    M-->>A: Skill {uri, frontmatter{name, description}, resources[{uri, digest, size}]}
    A->>M: resources/read(skill://<owner>/<skill>/SKILL.md) or skill://<skill>/SKILL.md
    alt owner is router (bundled)
        M->>M: embedded SKILL.md
    else plugin skill
        M->>Cat: file contents
        Cat-->>M: SKILL.md body (+ other files on demand)
    end
    M-->>A: resource contents
```

## Notes

- A skill is an Agent Skills directory: `SKILL.md` (frontmatter `name`, `description` + body)
  and optional supporting files, served through the MCP Skills extension (SEP-2640):
  `skills/list`, `skills/get` (request `{"uri":"skill://<owner>/<skill>/SKILL.md"}`),
  `resources/read` (D41). A skill's URI is its `SKILL.md` URI
  `skill://<owner>/<skill>/SKILL.md`; other files are `skill://<owner>/<skill>/<path>`.
  `skills/list` and `skills/get` return rmcp 3.17's `Skill {uri, frontmatter{name,
  description}, resources}` shape (file entries `{uri, digest, size}`); rmcp validates the
  URI/frontmatter/file list, and plugin skills failing validation are skipped with a WARN
  (D113). Skill names are unique per owner (`router` or plugin slug); two owners may share a
  name.
- **Bundled skills** (D65, D104): `atomic-router` (endpoints, models, `search_tool`, admin
  tools/plugins/security), `atomic-router-plugins`, `atomic-router-security` and
  `add-a-plugin` (build and install a provider module), owner `router`, 4 skills ≤ 64 KiB (D212, D238)
  (D153);
  embedded in the binary, not rows in `skills`.
- **Plugin skills** (D65): declared in the descriptor (`skills`), stored in `skills`, owner =
  plugin slug; served read-only under `skill://<slug>/<skill>/<path>`. The owner slug is
  `local_<wasm-stem>` for a local install and `github_<org>_<repo>__<asset>` for a GitHub
  install (D137).
- **Short skill URIs (D137):** `skills/get` and `resources/read` accept
  `skill://<skill>/<path>` (for example `skill://jobs/SKILL.md`) when exactly one owner
  has that skill; the response content URI is the canonical
  `skill://<owner>/<skill>/<path>` for `resources/read`, and `skills/get` returns the
  requested skill URI. Two owners with the same skill name → JSON-RPC `-32602` listing the
  candidate canonical URIs; unknown URI → an error whose message suggests the available
  canonical `SKILL.md` URIs (a missing path in `resources/read` suggests that skill's
  files; a non-`SKILL.md` path in `skills/get` suggests its `SKILL.md` URI).
- The server `instructions` field tells every connecting agent the router's skills exist and
  to read them first (D47); chat requests additionally carry the configured system-prompt
  injection (D129).
